//! A family's kid, scoped to the family by laravel-organization and keyed by a UUID, pairs a
//! device from a parent's phone, and the device works in that family alone: the guard refuses it
//! for another family, or with no family named, and the family's purge takes its devices. On
//! PostgreSQL the application connects as a role that row-level security holds; on MySQL and
//! SQLite the guard keeps the families apart alone.

#![cfg(feature = "organization")]

mod common;

use common::{Cluster, User, base, cluster_with, refusal, request, user};
use laravel::auth::{Authenticatable, Authenticated};
use laravel::db::Json as Column;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::http::Json;
use laravel::model::{create, model};
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_device_pairing::Error;
use laravel_device_pairing::prelude::*;
use laravel_organization::prelude::*;
use laravel_organization::{HasOrganizations, OrganizationServiceProvider};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

laravel::db::migrations!(fn organization_migrations = "tests/organization-migrations");

/// A family's kid, with no account.
#[belongs_to_organization]
#[model(table = "kids")]
pub struct Kid {
    pub id: Uuid,
    pub organization_id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl HasDevices for Kid {}

impl Authenticatable for Kid {
    type Id = Uuid;

    fn auth_id(&self) -> Uuid {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

impl Authenticatable for User {
    type Id = u64;

    fn auth_id(&self) -> u64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

impl HasOrganizations for User {}

fn postgres() -> bool {
    std::env::var("TEST_DATABASE_URL").is_ok_and(|url| url.starts_with("postgres"))
}

/// Housebell's routes for kids: the claim outside any family, and the kid's own behind the family
/// that `X-Organization` names, then the device guard. `/api/backwards/me` has them the other way
/// round.
fn families_app(url: &str) -> ApplicationBuilder {
    base(url)
        .with_migrations(organization_migrations())
        .with_providers(|providers| {
            providers.add(DevicePairingServiceProvider::new().guard::<Kid>());
            providers.add(OrganizationServiceProvider::<User>::new().row_level_security());
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/pair", laravel_device_pairing::claim);
                route
                    .middleware((
                        IdentifyOrganization::guests(),
                        laravel_device_pairing::authenticate_device::<Kid>(),
                    ))
                    .group(|route| {
                        route.get("/me", me);
                    });
                route
                    .middleware((
                        laravel_device_pairing::authenticate_device::<Kid>(),
                        IdentifyOrganization::guests(),
                    ))
                    .group(|route| {
                        route.get("/backwards/me", me);
                    });
            });
        })
}

/// `GET /api/me`: the kid, the device and the family.
async fn me(
    Authenticated(kid): Authenticated<Kid>,
    CurrentDevice(device): CurrentDevice,
    Current(family): Current<Organization>,
) -> Json<Value> {
    Json(json!({ "name": kid.name, "device": device.id, "family": family.slug }))
}

/// The database, migrated by its owner, and the application connected as `device_pairing_app` on
/// PostgreSQL, which refuses to start unless row-level security protects every scoped table.
async fn families() -> (Cluster, Application) {
    let cluster = cluster_with(1, |url, _| families_app(url)).await;
    let (url, required) = if postgres() {
        let url = cluster.url.replacen(
            "://postgres:password@",
            "://device_pairing_app:password@",
            1,
        );
        (url, "true")
    } else {
        (cluster.url.clone(), "false")
    };
    let app = families_app(&url)
        .with_env("ORGANIZATION_REQUIRE_RLS", required)
        .create();
    (cluster, app)
}

async fn family(name: &str, owner: &User) -> Organization {
    create!(Organization {
        name,
        owner_id: owner.id.cast_signed()
    })
    .await
    .unwrap()
}

/// A kid made in `family`, and a pairing for them made there, as a parent's phone would.
async fn kid_in(family: &Organization, name: &'static str) -> (Kid, String) {
    family
        .execute(|| async {
            let kid = create!(Kid { name }).await?;
            let pairing = kid.pair_device().await?;
            assert_eq!(pairing.pairing.organization_id, family.id);
            Ok((kid, pairing.code))
        })
        .await
        .unwrap()
}

/// `GET path` with `token`, for the family `slug` names, if any.
async fn get(app: &Application, path: &str, token: &str, slug: Option<&str>) -> TestResponse {
    let request = app
        .get(path)
        .token(token)
        .header("accept", "application/json");
    match slug {
        Some(slug) => request.header("x-organization", slug).await,
        None => request.await,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_works_only_in_the_family_it_was_paired_in() {
    let (_cluster, app) = families().await;
    let (smiths, joneses, maya, code, leo_code) = app
        .scope(async || {
            let smiths = family("Smiths", &user("Sam").await).await;
            let joneses = family("Joneses", &user("Alex").await).await;
            let (maya, code) = kid_in(&smiths, "Maya").await;
            let (_, leo_code) = kid_in(&joneses, "Leo").await;
            (smiths, joneses, maya, code, leo_code)
        })
        .await;

    // The device claims outside any family: the code names it...
    let paired = app
        .post("/api/pair")
        .json(json!({ "code": code, "name": "Maya's iPad" }))
        .await;
    paired
        .assert_created()
        .assert_json_path("organization", smiths.slug.as_str())
        .assert_json_missing_path("device.organization_id")
        .assert_json_path("device.owner_id", maya.id.to_string());
    let token = paired.json()["token"].as_str().unwrap().to_owned();

    get(&app, "/api/me", &token, Some(&smiths.slug))
        .await
        .assert_ok()
        .assert_json_path("name", "Maya")
        .assert_json_path("family", smiths.slug.as_str());

    let refused = json!({ "message": "This device isn't paired with this organization." });
    get(&app, "/api/me", &token, Some(&joneses.slug))
        .await
        .assert_status(403)
        .assert_json(&refused);
    // With no family named, laravel-organization refuses first...
    get(&app, "/api/me", &token, None).await.assert_status(404);
    // The guard before IdentifyOrganization has no family to check against, and says so.
    let backwards = get(&app, "/api/backwards/me", &token, Some(&smiths.slug)).await;
    backwards.assert_status(500);
    assert!(
        backwards.json()["message"]
            .as_str()
            .unwrap()
            .ends_with("put IdentifyOrganization::guests() before it on the route"),
        "{}",
        backwards.text()
    );

    // The Joneses' kid's device in the Smiths' family...
    let leo = app
        .post("/api/pair")
        .json(json!({ "code": leo_code, "name": "Leo's tablet" }))
        .await;
    leo.assert_created()
        .assert_json_path("organization", joneses.slug.as_str());
    let leo = leo.json()["token"].as_str().unwrap().to_owned();
    get(&app, "/api/me", &leo, Some(&smiths.slug))
        .await
        .assert_status(403);
    get(&app, "/api/me", &leo, Some(&joneses.slug))
        .await
        .assert_ok()
        .assert_json_path("name", "Leo");

    // No pairing is made outside any family, and a device paired outside one, as before the
    // feature was on, works in none: with the guard first, it would work in whichever the request
    // names...
    let stray = app
        .scope(async || {
            let kid = smiths
                .execute(|| create!(Kid { name: "Ada" }))
                .await
                .unwrap();
            assert_eq!(refusal(kid.pair_device().await), Error::NoOrganization);
            let device = DeviceToken::create()
                .owner_type("kid")
                .owner_id(kid.id.to_string())
                .organization_id(0)
                .name("Ada's iPad")
                .token(hex::encode(Sha256::digest("stray")))
                .abilities(Column(vec!["*".to_owned()]))
                .await
                .unwrap();
            format!("{}|stray", device.id)
        })
        .await;
    for slug in [&smiths.slug, &joneses.slug] {
        get(&app, "/api/me", &stray, Some(slug))
            .await
            .assert_status(403)
            .assert_json(&refused);
        get(&app, "/api/backwards/me", &stray, Some(slug))
            .await
            .assert_status(500);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_familys_purge_takes_its_pairings_and_devices() {
    let (_cluster, app) = families().await;
    let (smiths, joneses, token, leo) = app
        .scope(async || {
            let smiths = family("Smiths", &user("Sam").await).await;
            let joneses = family("Joneses", &user("Alex").await).await;
            let (_, code) = kid_in(&smiths, "Maya").await;
            let token = Pairing::claim(&request(), &code, "iPad")
                .await
                .unwrap()
                .token;
            kid_in(&smiths, "Ada").await;
            let (_, leo) = kid_in(&joneses, "Leo").await;
            let leo = Pairing::claim(&request(), &leo, "tablet")
                .await
                .unwrap()
                .token;
            (smiths, joneses, token, leo)
        })
        .await;
    let slug = smiths.slug.clone();

    app.scope(async || {
        let _files = laravel::storage::fake("local").unwrap();
        smiths.purge().await.unwrap();
        assert_eq!(DeviceToken::query().count().await.unwrap(), 1);
        assert_eq!(Pairing::query().count().await.unwrap(), 0);
    })
    .await;
    get(&app, "/api/me", &token, Some(&slug))
        .await
        .assert_status(404);
    get(&app, "/api/me", &leo, Some(&joneses.slug))
        .await
        .assert_ok();
}
