# laravel-device-pairing

Pair a device to an account in Laravel Rust apps: a signed-in phone shows a QR code or a short code, and the new device gets a token of its own. For a kid's tablet, a kiosk, a TV or a second screen, with no phone number or password on it.

- **Three steps.** `model.pair_device()` makes a single-use code, the device posts it to the `claim` handler, and `authenticate_device::<Model>()` signs its requests in as that model.
- **Any owner.** A device belongs to any model, whatever its key: an `i64`, a `Uuid`, a `String`. A kid with a UUID and no account can have one.
- **Safe on any number of servers.** Codes and tokens are kept only as hashes and compared in constant time; a code works once, for ten minutes, and claims are limited per IP address.

## Requirements

Rust 1.99, Laravel Rust 0.4 (`laravel-rust =0.4.0`), and PostgreSQL, MySQL or SQLite. The `organization` feature works with [laravel-organization](https://crates.io/crates/laravel-organization) 0.4.

## Install

```toml
[dependencies]
laravel-device-pairing = { git = "https://github.com/riseno/laravel-device-pairing", features = ["organization", "qr"] }
```

Leave out `organization` without [laravel-organization](https://crates.io/crates/laravel-organization), and `qr` if the app draws its QR codes itself. Until the first release it comes from GitHub, and `Cargo.lock` pins the commit.

## At a glance

```rust,no_run
# use laravel::auth::Authenticatable;
# #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid }
# impl Authenticatable for Person {
#     type Id = laravel::str::Uuid;
#     fn auth_id(&self) -> laravel::str::Uuid { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
# async fn chores() {}
use laravel::http::Json;
use laravel::routing::Router;
use laravel_device_pairing::prelude::*;
use laravel_device_pairing::NewPairing;

impl HasDevices for Person {}   // any key: i64, Uuid, String
// providers.add(DevicePairingServiceProvider::new().guard::<Person>());

// The parent's phone: POST /people/{person}/pairing, behind your own authorization
// (with organizations, `Scoped(person): Scoped<Person>`, as under Organizations)
pub async fn store(person: Person) -> laravel::Result<Json<NewPairing>> {
    let pairing = person.pair_device().abilities(["chores:read"]).await?;
    Ok(Json(pairing))   // {"code": "K7QF-M2XD", "url": "https://example.com/pair?code=K7QFM2XD", "expires_at": ..}
}

pub fn routes(route: &mut Router) {
    // The new device: {"code", "name", "model"} gets 201 {"token": "1|..", "device": {..}}
    route.post("/devices/pair", laravel_device_pairing::claim);

    // Then its own requests, with Authorization: Bearer 1|..
    route.middleware(laravel_device_pairing::authenticate_device::<Person>()).group(|route| {
        route.get("/chores", chores).middleware(CheckDeviceAbilities::new(["chores:read"]));
        route.delete("/device", sign_out);
    });
}

pub async fn sign_out(CurrentDevice(device): CurrentDevice) -> laravel::Result<()> {
    device.revoke().await?;   // or person.devices().revoke() for all of them
    Ok(())
}
```

## Contents

- [Setting up](#setting-up)
- [Pairing a device](#pairing-a-device)
- [Claiming the code](#claiming-the-code)
- [Signing in as the device](#signing-in-as-the-device)
- [Abilities](#abilities)
- [Signing devices out](#signing-devices-out)
- [Organizations](#organizations)
- [Events](#events)
- [Pruning](#pruning)
- [Security](#security)
- [Testing your app](#testing-your-app)
- [Testing the crate](#testing-the-crate)

## Setting up

Register the provider in `src/app.rs` with a guard for each model devices sign in as, then run `laravel migrate` for its two tables, `device_pairings` and `device_tokens`:

```rust,no_run
# use laravel::auth::Authenticatable;
# #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid }
# impl laravel_device_pairing::HasDevices for Person {}
# impl Authenticatable for Person {
#     type Id = laravel::str::Uuid;
#     fn auth_id(&self) -> laravel::str::Uuid { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
use laravel::Application;
use laravel_device_pairing::DevicePairingServiceProvider;

let app = Application::configure().with_providers(|providers| {
    providers.add(DevicePairingServiceProvider::new().guard::<Person>());
});
# let _ = app;
```

Mark the owner model with `HasDevices`. A model devices sign in as also needs `Authenticatable`, which a model without a password, such as a kid with no account, implements by hand:

```rust,no_run
use laravel::auth::Authenticatable;
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel::str::Uuid;
use laravel_device_pairing::HasDevices;

#[model(table = "people")]
pub struct Person {
    pub id: Uuid,
    pub name: String,
}

impl HasDevices for Person {}

impl Authenticatable for Person {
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
```

Keep the cache where every server sees it (`CACHE_STORE=redis` or `database`), as the claim limit lives there. Every setting is in [docs/api.md](docs/api.md#settings); booting fails, naming the setting, for one out of range.

## Pairing a device

`pair_device` makes a pairing for the model: a code of eight characters, which works once, for `DEVICE_PAIRING_MINUTES` (10). Whoever holds the code gets a device token for the model, so authorise the request first, as a parent's right to pair their own kid, and choose the abilities in code, not from the request:

```rust,no_run
# async fn example(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
use laravel::time::ToSpan;

let pairing = maya
    .pair_device()
    .abilities(["chores:read", "chores:complete"])   // default ["*"], everything
    .expires_in(5.minutes())                         // 1 to 1440 minutes; default DEVICE_PAIRING_MINUTES
    .await?;

pairing.code;        // "K7QF-M2XD", to type in
pairing.url;         // "https://example.com/pair?code=K7QFM2XD", for the QR code
pairing.expires_at;  // when it stops working
# Ok(()) }
```

Draw `pairing.url` as a QR code on the signed-in screen; returned as JSON, it's `{"code", "url", "expires_at"}` for the app that draws it. The URL is `DEVICE_PAIRING_URL`, by default `APP_URL` with `/pair`, plus `?code=`: point it at a page or an app link, such as `myapp://pair`; booting fails for one without its scheme. With the `qr` feature, `pairing.qr_svg()?` gives the QR code as SVG, as `Html` for a view:

```rust,no_run
# #[cfg(feature = "qr")] mod example {
use laravel::view::{View, data, view};

pub async fn show(maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<View> {
    let pairing = maya.pair_device().await?;
    Ok(view("pairing", data! { code => pairing.code }).with_html("qr", pairing.qr_svg()?))
}
# }
```

The code uses Crockford's base 32, with no I, L, O or U: case, spaces and dashes don't matter, and O, I and L read as 0, 1 and 1. Only its HMAC is kept, so `pairing.code` is the one time it's known; `NewPairing` has no `Debug`, so a log line can't hold it.

## Claiming the code

The new device posts the code, from the QR code or typed in, with its name and model. Mount the `claim` handler outside any guard, since the device has no token yet:

```rust,no_run
# use laravel::routing::Router;
# fn routes(route: &mut Router) {
// {"code": "K7QF-M2XD", "name": "Maya's iPad", "model": "iPad13,1"}
route.post("/devices/pair", laravel_device_pairing::claim);
# }
```

It answers `201` with `{"token": "1|..", "device": {..}}`, and with the `organization` feature `"organization"`: the device keeps the token and sends it as `Authorization: Bearer 1|..`. The `device` is the stored `DeviceToken`, as a parent's list of devices gets it too: `id`, `owner_type` and `owner_id` (the model's morph name and key), `name`, `model`, `abilities`, `last_used_at`, `created_at` and `updated_at`. Only the token's SHA-256 is kept, so this is the one time it's known. Set `DEVICE_PAIRING_TOKEN_PREFIX`, such as `hbd_`, and new tokens' secrets start with it (`1|hbd_..`), for secret scanners such as GitHub's to know; tokens made before keep working. A wrong, expired or used code is a `422` (`Error::InvalidCode`); more than `DEVICE_PAIRING_CLAIMS_PER_MINUTE` (10) from one IP address is a `429` with `Retry-After`, right code or not. An IPv6 /64 counts as one address, and its /48, which a tunnel broker gives anyone, gets ten times as many.

To answer with more, such as the person's name, write the handler yourself:

```rust,no_run
use laravel::http::{Json, StatusCode};
use laravel::validation::ValidRequest;
use laravel_device_pairing::{ClaimDevice, PairedDevice, Pairing};

pub async fn claim(request: ValidRequest<ClaimDevice>) -> laravel::Result<(StatusCode, Json<PairedDevice>)> {
    let paired = Pairing::claim(request.request(), &request.code, &request.name).await?;
    Ok((StatusCode::CREATED, Json(paired)))
}
```

`Pairing::claim` takes the request, so its claims count against the client's address, as `request.ip()` gives it once you trust your load balancer. Call it outside any database transaction, whose rollback would undo the count: inside one it refuses with `Error::InTransaction`. Two devices that claim one code at the same moment, on any servers, get one token between them; the other gets `InvalidCode`, as a used code does.

## Signing in as the device

`authenticate_device::<M>()` is the guard's middleware, as `auth:sanctum` is Sanctum's. It lets through requests whose token belongs to an `M`, and gives the handler the owner and the device:

```rust,no_run
# use laravel::auth::Authenticatable;
# #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid, pub name: String }
# impl laravel_device_pairing::HasDevices for Person {}
# impl Authenticatable for Person {
#     type Id = laravel::str::Uuid;
#     fn auth_id(&self) -> laravel::str::Uuid { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
use laravel::auth::Authenticated;
use laravel_device_pairing::CurrentDevice;

// behind laravel_device_pairing::authenticate_device::<Person>()
pub async fn show(Authenticated(maya): Authenticated<Person>, CurrentDevice(device): CurrentDevice) -> String {
    format!("{} on {}", maya.name, device.name)
}
```

It runs beside the app's own user guard, such as Sanctum's for parents: a kid's token never passes `laravel_sanctum::authenticate::<User>()`, and a parent's never passes this one. The names are Sanctum's with `device` in them (`authenticate_device`, `CheckDeviceAbilities`, `CheckForAnyDeviceAbility`), so an app imports both crates' middleware side by side, with no `as`. A guest, or a token that's wrong, revoked, another model's, or unused for `DEVICE_PAIRING_IDLE_DAYS` (when set), gets a `401` with `{"message": "Unauthenticated."}`, as `CurrentDevice` and the abilities middleware give on a route without the guard. `last_used_at` is written at most once a minute.

## Abilities

A device's token has the abilities its pairing gave, `["*"]` for everything. Check them on routes behind the guard, as Sanctum's `CheckAbilities` (`abilities:`) and `CheckForAnyAbility` (`ability:`) do for its tokens, or in code:

```rust,no_run
# use laravel::routing::Router;
# async fn index() {}
# async fn complete() {}
# fn routes(route: &mut Router, device: laravel_device_pairing::DeviceToken) {
use laravel_device_pairing::{CheckDeviceAbilities, CheckForAnyDeviceAbility};

route.get("/chores", index).middleware(CheckForAnyDeviceAbility::new(["chores:read", "chores:manage"]));
route.post("/chores/{chore}/done", complete).middleware(CheckDeviceAbilities::new(["chores:complete"]));

if device.can("chores:complete") { /* .. */ }
# }
```

A token without them gets a `403`, `Error::MissingAbility`.

## Signing devices out

```rust,no_run
# async fn example(maya: impl laravel_device_pairing::HasDevices, device: laravel_device_pairing::DeviceToken, id: i64) -> laravel::Result<()> {
device.revoke().await?;                              // this one, as CurrentDevice gives it
maya.devices().get().await?;                         // Maya's, for a list with name, model and last_used_at
maya.devices().find_or_fail(id).await?.revoke().await?;   // one from that list, by its id: a 404 for another's
maya.devices().revoke().await?;                      // all of Maya's, which says how many
# Ok(()) }
```

Each revoked device dispatches `DeviceRevoked`. `devices().revoke()` cancels the model's codes that no device has claimed yet too, so signing everything out after a code was seen leaves nothing to claim. There's no `devices().delete()`, as Sanctum's `tokens().delete()`: it would skip both, so the compiler points it at `revoke`. `devices().query()` is the query of the model's tokens, to count, order or page them. Revoke a model's devices before deleting it, or when it moves to another organization: a device whose owner is gone signs in as no one, until another model gets the same key, such as a kiosk named `lobby` again.

## Organizations

With the `organization` feature, a pairing and its device keep the organization that was current when the pairing was made, and the device works only in that organization. Make pairings on a route behind `IdentifyOrganization`, in the model's organization, and take a scoped model as `Scoped<Person>`, as laravel-organization binds it: outside any organization, `pair_device` fails with `Error::NoOrganization`. Put `IdentifyOrganization::guests()` before the device guard, once, so the organization is current when it checks:

```rust,no_run
# #[cfg(feature = "organization")] mod example {
# use laravel::auth::Authenticatable;
# #[laravel_organization::belongs_to_organization]
# #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid, pub organization_id: i64 }
# impl laravel_device_pairing::HasDevices for Person {}
# impl Authenticatable for Person {
#     type Id = laravel::str::Uuid;
#     fn auth_id(&self) -> laravel::str::Uuid { self.id }
#     fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> { None }
#     fn remember_token(&self) -> Option<&str> { None }
# }
# async fn chores() {}
use laravel::http::Json;
use laravel::routing::Router;
use laravel_device_pairing::{HasDevices, NewPairing};
use laravel_organization::{IdentifyOrganization, Scoped};

pub fn routes(route: &mut Router) {
    route.post("/devices/pair", laravel_device_pairing::claim);   // outside, as the code names it

    // The parent's phone, behind the app's own guard too, as (laravel_sanctum::authenticate::<User>(), IdentifyOrganization)
    route.middleware(IdentifyOrganization).group(|route| {
        route.post("/people/{person}/pairing", store);
    });

    // The device's own requests: the organization first, then the device guard
    route
        .middleware((IdentifyOrganization::guests(), laravel_device_pairing::authenticate_device::<Person>()))
        .group(|route| {
            route.get("/chores", chores);
        });
}

pub async fn store(Scoped(person): Scoped<Person>) -> laravel::Result<Json<NewPairing>> {
    Ok(Json(person.pair_device().abilities(["chores:read"]).await?))
}
# }
```

The claim answers with `"organization"`, the slug the device sends in the `X-Organization` header (or whatever resolver the app uses). A token used for another organization gets a `403`, `Error::OtherOrganization`, as does a device paired outside any organization, such as before the feature was on. With the guard before `IdentifyOrganization::guests()`, or on a route without it, no organization is current when the guard checks, and every device gets a `500`, `Error::OrganizationNotIdentified`, whose message says to put `IdentifyOrganization::guests()` first: in that order the guard would pass a device that `guests()` then lets into whichever organization the request names. With [row-level security](https://docs.rs/laravel-organization/latest/laravel_organization/rls/) on the owner's table, the guard loads the owner inside the request's organization, so it reaches only that family's people. The package's two tables have no row-level security, like Sanctum's: the claim and the guard read them before the organization is known. They're central, so organizations with a database of their own (`DatabasePerOrganization`) aren't supported yet. An organization's purge deletes its pairings and devices.

## Events

`DevicePaired` when a device claims a code, and `DeviceRevoked` when one is signed out, each with the `DeviceToken`. A listener's error is reported, not returned, so it never fails the claim or the sign-out.

```rust,no_run
use laravel::event::{Event, listener};
use laravel_device_pairing::DevicePaired;

#[listener]
pub async fn audit(event: Event<DevicePaired>) -> laravel::Result<()> {
    println!("{} paired to {} {}", event.device.name, event.device.owner_type, event.device.owner_id);
    Ok(())
}
```

A `DevicePaired` listener runs where the claim does, outside any organization, so with row-level security on the owner's table it loads the owner inside the device's organization:

```rust,no_run
# #[cfg(feature = "organization")] mod example {
# #[laravel_organization::belongs_to_organization]
# #[laravel::model::model(table = "people")] pub struct Person { pub id: laravel::str::Uuid, pub organization_id: i64, pub name: String }
# impl laravel_device_pairing::HasDevices for Person {}
use laravel::event::{Event, listener};
use laravel_device_pairing::DevicePaired;
use laravel_organization::Organization;

#[listener]
pub async fn tell_the_parents(event: Event<DevicePaired>) -> laravel::Result<()> {
    let family = Organization::find_or_fail(event.device.organization_id).await?;
    if let Some(kid) = family.execute(|| event.device.owner::<Person>()).await? {
        println!("{} paired {}", kid.name, event.device.name);
    }
    Ok(())
}
# }
```

## Pruning

`device-pairing:prune` runs hourly from the provider: it deletes expired pairings and, with `DEVICE_PAIRING_IDLE_DAYS` set, device tokens unused that long.

## Security

- **What's kept.** A pairing is the HMAC-SHA256 of its code under `APP_KEY` (so a copy of the database doesn't give the codes back, as hashing every 40-bit code would), whose model it's for and with what abilities, until it's claimed or pruned. Codes keep working across an `APP_PREVIOUS_KEYS` rotation. A device token is the SHA-256 of its secret, 40 characters after any prefix: not keyed, so rotating `APP_KEY` signs no device out.
- **Codes.** Eight characters from the operating system's randomness (40 bits), ten minutes, once. A claim looks the code up by its HMAC and compares it in constant time; then one `DELETE` spends it, so of claims at once on several servers only one finds the row. The limit is a compare-and-swap in the shared cache, counted before the code is checked, IPv6 by /64 and by /48.
- **Guessing from many addresses.** Each address gets `DEVICE_PAIRING_CLAIMS_PER_MINUTE` guesses a minute, and an IPv6 /48 ten times that. A guess matches each code waiting at that moment with a chance of one in 2^40, about a trillion, so what the limit can't hold back is a botnet guessing from many thousands of addresses for days: watch the rate of `422`s, and keep `.expires_in(..)` short.
- **Tokens.** `{id}|{secret}`, the secret starting with `DEVICE_PAIRING_TOKEN_PREFIX` when it's set, found by the id and compared with the stored hash in constant time. Neither the code nor the token is in the package's `Debug`s, errors or log lines; the framework's `Request` prints its input in its `Debug`, a claim's code too.
- **Your part.** Authorise the pairing request for the model, as `Scoped<Person>` with the parent's role does, and choose the abilities in code; whoever holds the code gets them. A device's `name` and `model` are its own words: escape them where you show them. Give each model devices sign in as its own morph name: booting fails when two guards' models share one, as a device of one would sign in as the other.

## Testing your app

A test gets a device token as a device does: it makes a pairing, with organizations inside `family.execute(..)`, and posts the code to the app's claim route.

```rust,no_run
# async fn example(app: laravel::Application, maya: impl laravel_device_pairing::HasDevices) -> laravel::Result<()> {
use laravel::testing::prelude::*;

let pairing = maya.pair_device().abilities(["chores:read"]).await?;
let claimed = app.post("/api/devices/pair").json(json!({ "code": pairing.code, "name": "iPad" })).await;
let token = claimed.json()["token"].as_str().unwrap().to_owned();

app.get("/api/chores").token(&token).await.assert_ok();
# Ok(()) }
```

The claims count against the test's address as any others do, so a test that claims more than `DEVICE_PAIRING_CLAIMS_PER_MINUTE` codes sends some from another, with `.with_ip([203, 0, 113, 7])`.

## Testing the crate

With the `organization` feature every device is in an organization, so `tests/pairing.rs` runs without it and `tests/organization.rs` with it: `cargo test --features qr,laravel/database-sqlite` and `cargo test --all-features --features laravel/database-sqlite` run everything on SQLite. To run on PostgreSQL or MySQL, start one and point `TEST_DATABASE_URL` at it; each test creates and drops its own database there:

```sh
docker run -d --name dp-pg -e POSTGRES_PASSWORD=password -p 57177:5432 postgres:16
export TEST_DATABASE_URL=postgres://postgres:password@127.0.0.1:57177/device_pairing
cargo test --features qr,laravel/database-postgres --lib --tests
cargo test --all-features --features laravel/database-postgres --lib --tests

docker run -d --name dp-mysql -e MYSQL_ROOT_PASSWORD=password -p 34177:3306 mysql:8.4
export TEST_DATABASE_URL=mysql://root:password@127.0.0.1:34177/device_pairing
cargo test --features qr,laravel/database-mysql --lib --tests
cargo test --all-features --features laravel/database-mysql --lib --tests
```

On PostgreSQL, `tests/organization.rs` connects as a role without `BYPASSRLS`, with row-level security required.
