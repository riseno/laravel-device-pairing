//! Pairing a device end to end: the code, the claim, the token and the guard, on any key type,
//! and what keeps it safe: hashes only, one device a code on any number of servers, expiry, the
//! claim limit, revoking and idle tokens. Without the `organization` feature, which holds every
//! device to an organization: `tests/organization.rs` has those.

#![cfg(not(feature = "organization"))]

mod common;

use common::{
    APP_KEY, Kiosk, Person, application, cluster, cluster_with, kiosk_named, pairing, person,
    refusal, request, request_from,
};
use hmac::{Hmac, KeyInit, Mac};
use laravel::auth::Authenticatable;
use laravel::db;
use laravel::event;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::rate_limit::TooManyAttempts;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel_device_pairing::prelude::*;
use laravel_device_pairing::{DevicePaired, DevicePairingServiceProvider, DeviceRevoked, Error};
use serde_json::json;
use sha2::{Digest, Sha256};

const T0: &str = "2026-12-22T09:00:00Z";

/// `POST /api/pair` from `ip`, as a new device would send it.
async fn claim(app: &Application, code: &str, ip: [u8; 4]) -> TestResponse {
    app.post("/api/pair")
        .with_ip(ip)
        .json(json!({ "code": code, "name": "Maya's iPad", "model": "iPad13,1" }))
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_pairs_with_the_code_and_signs_in_as_the_kid() {
    let cluster = cluster(1).await;
    let app = cluster.app();
    cluster.travel_to(T0);
    let (maya, new, events) = cluster
        .on(async || {
            let events = event::fake();
            let maya = person("Maya").await;
            let new = maya.pair_device().abilities(["chores:read"]).await.unwrap();
            (maya, new, events)
        })
        .await;

    let shown = serde_json::to_value(&new).unwrap();
    assert_eq!(shown["code"], new.code.as_str());
    assert_eq!(shown["expires_at"], "2026-12-22T09:10:00Z");
    assert_eq!(shown.as_object().unwrap().len(), 3, "{shown}");
    assert_eq!(new.code.len(), 9);
    assert_eq!(&new.code[4..5], "-");
    let typed = new.code.replace('-', "");
    assert_eq!(new.url, format!("https://housebell.test/pair?code={typed}"));
    assert_eq!(new.pairing.owner_type, "person");
    assert_eq!(new.pairing.owner_id, maya.id.to_string());

    // Typed in lower case, as a person might...
    let paired = claim(app, &new.code.to_lowercase(), [203, 0, 113, 7]).await;
    paired.assert_created();
    let body = paired.json();
    let token = body["token"].as_str().unwrap().to_owned();
    assert!(
        token.starts_with(&format!("{}|", body["device"]["id"])),
        "{token}"
    );
    assert_eq!(body["device"]["name"], "Maya's iPad");
    assert_eq!(body["device"]["model"], "iPad13,1");
    assert_eq!(body["device"]["owner_type"], "person");
    assert_eq!(body["device"]["owner_id"], maya.id.to_string());
    assert_eq!(body["device"]["abilities"], json!(["chores:read"]));
    assert!(body["device"].get("token").is_none(), "{body}");
    assert!(body["device"].get("organization_id").is_none(), "{body}");

    let me = app.get("/api/me").token(&token).await;
    me.assert_ok().assert_json(json!({
        "id": maya.id,
        "name": "Maya",
        "device": body["device"]["id"],
    }));
    app.get("/api/chores")
        .token(&token)
        .await
        .assert_ok()
        .assert_see("chores");
    app.get("/api/rewards")
        .token(&token)
        .header("accept", "application/json")
        .await
        .assert_status(403)
        .assert_json(json!({
            "message": "This device isn't allowed to do that: it needs rewards:read or rewards:manage."
        }));
    // The guard and the abilities without it give a guest one answer...
    for path in ["/api/me", "/api/unguarded"] {
        app.get(path)
            .header("accept", "application/json")
            .await
            .assert_status(401)
            .assert_json(json!({ "message": "Unauthenticated." }));
    }

    // Another device of Maya's, with other abilities, and one with every ability...
    let (rewards, every) = cluster
        .on(async || {
            let rewards = maya
                .pair_device()
                .abilities(["rewards:read"])
                .await
                .unwrap();
            let rewards = Pairing::claim(&request(), &rewards.code, "TV")
                .await
                .unwrap()
                .token;
            let every = Pairing::claim(&request(), &pairing(&maya).await.code, "Mac")
                .await
                .unwrap()
                .token;
            (rewards, every)
        })
        .await;
    app.get("/api/chores")
        .token(&rewards)
        .header("accept", "application/json")
        .await
        .assert_status(403)
        .assert_json(
            json!({ "message": "This device isn't allowed to do that: it needs chores:read." }),
        );
    app.get("/api/rewards").token(&rewards).await.assert_ok();
    for path in ["/api/chores", "/api/rewards"] {
        app.get(path).token(&every).await.assert_ok();
    }

    cluster
        .on(async || {
            events.assert_dispatched_times::<DevicePaired>(3);
            events.assert_dispatched_where::<DevicePaired>(|paired| {
                paired.device.owner_id == maya.id.to_string() && paired.device.name == "Maya's iPad"
            });
            let devices = maya.devices().get().await.unwrap();
            assert_eq!(devices.len(), 3);
            assert!(
                devices
                    .iter()
                    .all(|device| device.last_used_at == Some(T0.parse().unwrap()))
            );
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_code_and_the_token_are_kept_only_as_hashes() {
    let cluster = cluster(1).await;
    cluster
        .on(async || {
            let maya = person("Maya").await;
            let new = pairing(&maya).await;
            let typed = new.code.replace('-', "");

            // Every column of the row, as `Debug` prints them...
            let rows = Pairing::query().get().await.unwrap();
            assert_eq!(rows.len(), 1);
            let row = format!("{:?}", rows[0]);
            assert!(!row.contains(&typed) && !row.contains(&new.code), "{row}");
            let key = laravel::crypt::Encrypter::from_config(&laravel::config().app).unwrap();
            let mut mac = Hmac::<Sha256>::new_from_slice(key.key()).unwrap();
            mac.update(format!("laravel-device-pairing:{typed}").as_bytes());
            assert_eq!(rows[0].code_hash, hex::encode(mac.finalize().into_bytes()));
            assert!(
                serde_json::to_value(&new.pairing)
                    .unwrap()
                    .get("code_hash")
                    .is_none(),
                "a pairing serializes without its hash"
            );

            let paired = Pairing::claim(&request(), &new.code, "Maya's iPad")
                .await
                .unwrap();
            let (id, secret) = paired.token.split_once('|').unwrap();
            assert_eq!(id, paired.device.id.to_string());
            assert_eq!(secret.len(), 40);
            let rows = DeviceToken::query().get().await.unwrap();
            let row = format!("{:?}", rows[0]);
            assert!(!row.contains(secret), "{row}");
            assert_eq!(
                rows[0].token,
                hex::encode(Sha256::digest(secret.as_bytes()))
            );
            assert!(
                serde_json::to_value(&paired.device)
                    .unwrap()
                    .get("token")
                    .is_none()
            );

            assert_eq!(
                DeviceToken::find_token(&paired.token)
                    .await
                    .unwrap()
                    .map(|device| device.id),
                Some(paired.device.id)
            );
            let wrong = format!("{id}|{}", secret.replace(&secret[..1], "#"));
            assert!(DeviceToken::find_token(&wrong).await.unwrap().is_none());
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_token_prefix_marks_new_tokens_and_old_ones_still_work() {
    // The second server has the prefix, as after the deploy that set it...
    let cluster = cluster_with(2, |url, i| {
        let app = application(url);
        if i == 1 {
            app.with_env("DEVICE_PAIRING_TOKEN_PREFIX", "hbd_")
        } else {
            app
        }
    })
    .await;
    let maya = cluster.on(async || person("Maya").await).await;
    let old = cluster
        .on(async || Pairing::claim(&request(), &pairing(&maya).await.code, "iPad").await)
        .await
        .unwrap()
        .token;
    let new = cluster.apps[1]
        .scope(async || Pairing::claim(&request(), &pairing(&maya).await.code, "TV").await)
        .await
        .unwrap()
        .token;
    let (_, secret) = new.split_once('|').unwrap();
    assert!(secret.starts_with("hbd_") && secret.len() == 44, "{new}");
    let stored = cluster
        .on(async || DeviceToken::find_token(&new).await)
        .await
        .unwrap()
        .unwrap()
        .token;
    assert_eq!(stored, hex::encode(Sha256::digest(secret.as_bytes())));
    for token in [&old, &new] {
        cluster.apps[1]
            .get("/api/me")
            .token(token)
            .await
            .assert_ok();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_pairs_one_device_when_many_claim_it_at_once() {
    let cluster = cluster(4).await;
    let code = cluster
        .on(async || pairing(&person("Maya").await).await.code)
        .await;
    for round in 0..3 {
        let code = if round == 0 {
            code.clone()
        } else {
            cluster
                .on(async || pairing(&person("Leo").await).await.code)
                .await
        };
        let results = cluster
            .race(10, |i| {
                let code = code.clone();
                Box::pin(async move {
                    let from = request_from([198, 51, 100, u8::try_from(i).unwrap()]);
                    Pairing::claim(&from, code, format!("device {i}"))
                        .await
                        .map(|paired| paired.device.id)
                })
            })
            .await;
        let won: Vec<_> = results.iter().filter(|result| result.is_ok()).collect();
        assert_eq!(won.len(), 1, "one device gets the token: {results:?}");
        for lost in results.into_iter().filter(Result::is_err) {
            assert_eq!(refusal(lost), Error::InvalidCode);
        }
    }
    cluster
        .on(async || {
            assert_eq!(db::table("device_tokens").count().await.unwrap(), 3);
            assert_eq!(db::table("device_pairings").count().await.unwrap(), 0);
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_works_until_it_expires() {
    let cluster = cluster(1).await;
    cluster.travel_to(T0);
    let (ten, one, used) = cluster
        .on(async || {
            let maya = person("Maya").await;
            let ten = pairing(&maya).await;
            let one = maya.pair_device().expires_in(1.minutes()).await.unwrap();
            let used = pairing(&maya).await;
            Pairing::claim(&request(), &used.code, "first")
                .await
                .unwrap();
            (ten, one, used)
        })
        .await;

    cluster.travel_to("2026-12-22T09:01:00Z");
    cluster
        .on(async || {
            assert_eq!(
                refusal(Pairing::claim(&request(), &one.code, "late").await),
                Error::InvalidCode
            );
            assert_eq!(
                refusal(Pairing::claim(&request(), &used.code, "again").await),
                Error::InvalidCode
            );
        })
        .await;
    cluster.travel_to("2026-12-22T09:10:00Z");
    cluster
        .on(async || {
            assert_eq!(
                refusal(Pairing::claim(&request(), &ten.code, "late").await),
                Error::InvalidCode
            );
        })
        .await;

    // 1 to 1440 minutes, as DEVICE_PAIRING_MINUTES: a code that lives longer is guessed longer...
    cluster
        .on(async || {
            let maya = person("Maya").await;
            for lifetime in [1441.minutes(), 30.days(), 59.seconds(), (-5).minutes()] {
                let refused = maya.pair_device().expires_in(lifetime).await.err();
                let refused = refused.map(|error| error.to_string()).unwrap_or_default();
                assert!(
                    refused.contains("give 1 to 1440 minutes"),
                    "{lifetime}: {refused}"
                );
            }
            maya.pair_device().expires_in(24.hours()).await.unwrap();
        })
        .await;

    // Just before the end...
    let fresh = common::cluster(1).await;
    fresh.travel_to(T0);
    let code = fresh
        .on(async || pairing(&person("Leo").await).await.code)
        .await;
    fresh.travel_to("2026-12-22T09:09:59Z");
    fresh
        .on(async || Pairing::claim(&request(), &code, "in time").await.unwrap())
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claims_are_limited_per_ip_address_right_or_wrong() {
    let cluster = cluster(2).await;
    let app = cluster.app();
    // The limits fill back up as time passes, so it stands still...
    cluster.travel_to(T0);
    let code = cluster
        .on(async || pairing(&person("Maya").await).await.code)
        .await;

    for _ in 0..10 {
        claim(app, "AAAA-AAAA", [203, 0, 113, 7])
            .await
            .assert_status(422)
            .assert_json(json!({
                "message": "That pairing code isn't right, or it has expired or been used. Ask for a new one."
            }));
    }
    // Past the limit, the right code too, on another server...
    claim(&cluster.apps[1], &code, [203, 0, 113, 7])
        .await
        .assert_status(429)
        .assert_header_present("retry-after");
    // Another address still claims.
    claim(app, &code, [198, 51, 100, 1]).await.assert_created();

    cluster
        .on(async || {
            let refused = Pairing::claim(&request_from([203, 0, 113, 7]), "AAAA-AAAA", "x")
                .await
                .err()
                .unwrap();
            assert!(
                refused.downcast_ref::<TooManyAttempts>().is_some(),
                "{refused}"
            );
            // A claim in code counts against its request's address too, so another's still works:
            // there's no limit that everyone shares, for anyone's wrong codes to fill.
            let leos = pairing(&person("Leo").await).await;
            Pairing::claim(&request_from([198, 51, 100, 2]), &leos.code, "Leo's iPad")
                .await
                .unwrap();
            // An IPv6 /64 is one client...
            for i in 0..10_u16 {
                let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, 2, i, 0, 0, 1);
                let _ = Pairing::claim(&request_from(ip), "AAAA-AAAA", "x").await;
            }
            let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, 2, 0xffff, 0, 0, 9);
            let refused = Pairing::claim(&request_from(ip), "AAAA-AAAA", "x")
                .await
                .err()
                .unwrap();
            assert!(
                refused.downcast_ref::<TooManyAttempts>().is_some(),
                "{refused}"
            );
            // ...and its /48, which a tunnel broker gives anyone, ten times as many: the ten
            // claims from 2001:db8:1:2::/64 above, and ten from each of nine more /64s.
            for network in 3..12 {
                for _ in 0..10 {
                    let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, network, 0, 0, 0, 1);
                    let refused = Pairing::claim(&request_from(ip), "AAAA-AAAA", "x").await;
                    assert_eq!(refusal(refused), Error::InvalidCode);
                }
            }
            let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, 12, 0, 0, 0, 1);
            let refused = Pairing::claim(&request_from(ip), "AAAA-AAAA", "x")
                .await
                .err()
                .unwrap();
            assert!(
                refused.downcast_ref::<TooManyAttempts>().is_some(),
                "{refused}"
            );
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_pair_to_models_of_any_key_and_sign_in_only_as_their_own_type() {
    let cluster = cluster(1).await;
    let app = cluster.app();
    let (maya, lobby) = cluster
        .on(async || {
            let maya = person("Maya").await;
            let lobby = kiosk_named("lobby").await;
            let kid = Pairing::claim(&request(), &pairing(&maya).await.code, "iPad")
                .await
                .unwrap();
            let kiosk = lobby.pair_device().await.unwrap();
            assert_eq!(kiosk.pairing.owner_type, "kiosk");
            assert_eq!(kiosk.pairing.owner_id, "lobby");
            let kiosk = Pairing::claim(&request(), &kiosk.code, "Lobby TV")
                .await
                .unwrap();

            assert_eq!(
                kiosk
                    .device
                    .owner::<Kiosk>()
                    .await
                    .unwrap()
                    .map(|kiosk| kiosk.id),
                Some("lobby".to_owned())
            );
            assert!(kiosk.device.owner::<Person>().await.unwrap().is_none());
            assert_eq!(
                kid.device
                    .owner::<Person>()
                    .await
                    .unwrap()
                    .map(|person| person.id),
                Some(maya.id)
            );
            ((maya, kid.token), (lobby, kiosk.token))
        })
        .await;
    let ((maya, kid), (lobby, kiosk)) = (maya, lobby);

    app.get("/api/kiosk")
        .token(&kiosk)
        .await
        .assert_ok()
        .assert_see("lobby");
    app.get("/api/me")
        .token(&kid)
        .await
        .assert_ok()
        .assert_json_path("id", maya.id);
    // Each guard takes its own type's tokens only...
    for (path, token) in [("/api/me", &kiosk), ("/api/kiosk", &kid)] {
        app.get(path)
            .token(token)
            .header("accept", "application/json")
            .await
            .assert_status(401);
    }
    cluster
        .on(async || {
            assert_eq!(lobby.devices().query().count().await.unwrap(), 1);
            assert_eq!(maya.devices().query().count().await.unwrap(), 1);
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_or_all_of_them_can_be_signed_out() {
    let cluster = cluster(1).await;
    let app = cluster.app();
    let (maya, tokens, leo_token, events) = cluster
        .on(async || {
            let events = event::fake();
            let maya = person("Maya").await;
            let mut tokens = Vec::new();
            for name in ["iPad", "TV", "Watch"] {
                tokens.push(
                    Pairing::claim(&request(), &pairing(&maya).await.code, name)
                        .await
                        .unwrap()
                        .token,
                );
            }
            let leo = person("Leo").await;
            let leo_token = Pairing::claim(&request(), &pairing(&leo).await.code, "iPad")
                .await
                .unwrap()
                .token;
            (maya, tokens, leo_token, events)
        })
        .await;

    app.delete("/api/device")
        .token(&tokens[0])
        .await
        .assert_ok();
    let guest = |token: String| async move {
        app.get("/api/me")
            .token(token)
            .header("accept", "application/json")
            .await
            .assert_status(401);
    };
    guest(tokens[0].clone()).await;
    app.get("/api/me").token(&tokens[1]).await.assert_ok();

    let id = |token: &str| token.split_once('|').unwrap().0.parse::<i64>().unwrap();
    cluster
        .on(async || {
            // One from the parent's list, by its id, which finds only Maya's...
            let leos = maya.devices().find_or_fail(id(&leo_token)).await;
            assert_eq!(leos.err().unwrap().status().as_u16(), 404);
            let tv = maya.devices().find_or_fail(id(&tokens[1])).await.unwrap();
            assert!(tv.revoke().await.unwrap());

            // A code shown but not yet claimed, as one a stranger read off the screen...
            let pending = pairing(&maya).await;
            let leos = pairing(&person("Leo").await).await;
            assert_eq!(maya.devices().revoke().await.unwrap(), 1);
            assert_eq!(
                refusal(Pairing::claim(&request(), &pending.code, "stranger").await),
                Error::InvalidCode
            );
            Pairing::claim(&request(), &leos.code, "TV").await.unwrap();
            assert_eq!(maya.devices().revoke().await.unwrap(), 0);
            events.assert_dispatched_times::<DeviceRevoked>(3);
            events.assert_dispatched_where::<DeviceRevoked>(|revoked| revoked.device.name == "TV");
        })
        .await;
    guest(tokens[1].clone()).await;
    guest(tokens[2].clone()).await;
    app.get("/api/me").token(&leo_token).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_device_signs_out_and_is_pruned() {
    let cluster = cluster_with(1, |url, _| {
        application(url).with_env("DEVICE_PAIRING_IDLE_DAYS", "30")
    })
    .await;
    let app = cluster.app();
    cluster.travel_to(T0);
    let (maya, token, kept) = cluster
        .on(async || {
            let maya = person("Maya").await;
            let token = Pairing::claim(&request(), &pairing(&maya).await.code, "iPad")
                .await
                .unwrap()
                .token;
            let kept = Pairing::claim(&request(), &pairing(&maya).await.code, "TV")
                .await
                .unwrap()
                .token;
            (maya, token, kept)
        })
        .await;
    let last_used = async || {
        cluster
            .on(async || {
                let device = DeviceToken::find_token(&token).await.unwrap().unwrap();
                device.last_used_at.map(|at| at.to_string())
            })
            .await
    };

    app.get("/api/me").token(&token).await.assert_ok();
    assert_eq!(last_used().await.as_deref(), Some("2026-12-22T09:00:00Z"));
    // Written at most once a minute...
    cluster.travel_to("2026-12-22T09:00:59Z");
    app.get("/api/me").token(&token).await.assert_ok();
    assert_eq!(last_used().await.as_deref(), Some("2026-12-22T09:00:00Z"));
    cluster.travel_to("2026-12-22T09:01:01Z");
    app.get("/api/me").token(&token).await.assert_ok();
    assert_eq!(last_used().await.as_deref(), Some("2026-12-22T09:01:01Z"));

    // `kept` was last used, by its pairing, at 09:00; `token` at 09:01:01.
    cluster.travel_to("2027-01-21T09:00:30Z");
    app.get("/api/me")
        .token(&kept)
        .header("accept", "application/json")
        .await
        .assert_status(401);
    app.get("/api/me").token(&token).await.assert_ok();

    let pending = cluster.on(async || pairing(&maya).await).await;
    cluster.travel_to("2027-03-01T09:00:00Z");
    app.command("device-pairing:prune")
        .await
        .assert_successful()
        .assert_error_output_contains("Pruned 1 expired pairings.")
        .assert_error_output_contains("Pruned 2 device tokens unused for 30 days.");
    cluster
        .on(async || {
            assert_eq!(db::table("device_tokens").count().await.unwrap(), 0);
            assert_eq!(db::table("device_pairings").count().await.unwrap(), 0);
            assert_eq!(
                refusal(Pairing::claim(&request(), &pending.code, "late").await),
                Error::InvalidCode
            );
        })
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_malformed_or_wrong_token_is_a_guest() {
    let cluster = cluster(1).await;
    let app = cluster.app();
    let token = cluster
        .on(async || {
            Pairing::claim(
                &request(),
                &pairing(&person("Maya").await).await.code,
                "iPad",
            )
            .await
            .unwrap()
            .token
        })
        .await;
    let (id, secret) = token.split_once('|').unwrap();
    for wrong in [
        String::new(),
        secret.to_owned(),
        format!("x|{secret}"),
        format!("{}|{secret}", id.parse::<i64>().unwrap() + 1),
        format!("{id}|{}", &secret[1..]),
        format!("{id}|"),
    ] {
        app.get("/api/me")
            .token(&wrong)
            .header("accept", "application/json")
            .await
            .assert_status(401);
    }
    app.get("/api/me").token(&token).await.assert_ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claim_checks_its_input_and_refuses_inside_a_transaction() {
    let cluster = cluster(1).await;
    let app = cluster.app();
    app.post("/api/pair")
        .json(json!({ "code": "", "model": "x".repeat(256) }))
        .await
        .assert_invalid(&["code", "name", "model"]);
    cluster
        .on(async || {
            let code = pairing(&person("Maya").await).await.code;
            let refused =
                db::transaction(async |_| Pairing::claim(&request(), &code, "iPad").await).await;
            assert_eq!(refusal(refused), Error::InTransaction);
            Pairing::claim(&request(), &code, "iPad").await.unwrap();
        })
        .await;
}

/// Whether an application with `provider` and `envs` boots, and the error that stops it.
async fn boot(provider: DevicePairingServiceProvider, envs: &[(&str, &str)]) -> Result<(), String> {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("APP_KEY", APP_KEY)
        .with_envs(envs.iter().copied())
        .with_providers(move |providers| {
            providers.add(provider.clone());
        })
        .create()
        .boot()
        .await
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// A kid of another part of the app, whose morph name is a `Person`'s.
#[model(table = "kids", morph = "person")]
pub struct Kid {
    pub id: String,
}

impl HasDevices for Kid {}

impl Authenticatable for Kid {
    type Id = String;

    fn auth_id(&self) -> String {
        self.id.clone()
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn boot_names_the_setting_to_fix() {
    assert_eq!(boot(DevicePairingServiceProvider::new(), &[]).await, Ok(()));
    let same = DevicePairingServiceProvider::new()
        .guard::<Person>()
        .guard::<Kiosk>()
        .guard::<Person>();
    assert_eq!(boot(same, &[]).await, Ok(()));
    // A device of a `Kid` would sign in as the `Person` with its key...
    let clash = DevicePairingServiceProvider::new()
        .guard::<Person>()
        .guard::<Kid>();
    let error = boot(clash, &[]).await.expect_err("boot refuses it");
    assert!(
        error.contains("pairing::Kid have the same morph name, `person`"),
        "{error}"
    );
    for (setting, value, expected) in [
        (
            "DEVICE_PAIRING_MINUTES",
            "0",
            "DEVICE_PAIRING_MINUTES is 0: give 1 to 1440",
        ),
        (
            "DEVICE_PAIRING_IDLE_DAYS",
            "-1",
            "DEVICE_PAIRING_IDLE_DAYS is -1: give 0 to 36500",
        ),
        (
            "DEVICE_PAIRING_CLAIMS_PER_MINUTE",
            "0",
            "DEVICE_PAIRING_CLAIMS_PER_MINUTE is 0: give 1 to 10000",
        ),
        (
            "DEVICE_PAIRING_TOKEN_PREFIX",
            "hb d",
            "DEVICE_PAIRING_TOKEN_PREFIX is \"hb d\": give letters, digits, _ and -",
        ),
        (
            "DEVICE_PAIRING_URL",
            "not a url",
            "DEVICE_PAIRING_URL is \"not a url\": give a URL with its scheme",
        ),
    ] {
        let error = boot(DevicePairingServiceProvider::new(), &[(setting, value)])
            .await
            .expect_err("boot refuses it");
        assert!(error.contains(expected), "{error}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_qr_url_follows_device_pairing_url() {
    let cluster = cluster_with(1, |url, _| {
        application(url).with_env("DEVICE_PAIRING_URL", "housebell://pair?from=parent")
    })
    .await;
    cluster
        .on(async || {
            let new = pairing(&person("Maya").await).await;
            assert_eq!(
                new.url,
                format!(
                    "housebell://pair?from=parent&code={}",
                    new.code.replace('-', "")
                )
            );
            #[cfg(feature = "qr")]
            {
                let svg = new.qr_svg().unwrap().into_string();
                assert!(svg.contains("<svg") && svg.contains("</svg>"), "{svg}");
            }
        })
        .await;
}
