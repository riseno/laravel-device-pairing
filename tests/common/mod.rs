//! A cluster of application instances in one process, sharing one database and one cache store
//! the way separate servers do: each `Application` has its own connection pool, container and
//! clock, and the database (holding the cache's rows too) is the only thing they share. Every
//! test gets a database of its own, migrated for real.
//!
//! The database is SQLite in a file, or the server `TEST_DATABASE_URL` names, as CI's PostgreSQL
//! and MySQL jobs do: each test creates its own database there.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

use laravel::auth::{Authenticatable, Authenticated};
use laravel::axum::body::Body;
use laravel::axum::extract::ConnectInfo;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::http::{Json, Request};
use laravel::model::{create, model};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_device_pairing::prelude::*;
use laravel_device_pairing::{Error, NewPairing};
use serde_json::{Value, json};

laravel::db::migrations!(fn migrations = "tests/migrations");

/// A parent, with the integer key `laravel new` gives users.
#[model]
pub struct User {
    pub id: u64,
    pub name: String,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A kid, with no account and a UUID key.
#[model(table = "people")]
pub struct Person {
    pub id: Uuid,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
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

/// A kiosk, keyed by a name of its own.
#[model]
pub struct Kiosk {
    pub id: String,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl HasDevices for Kiosk {}

impl Authenticatable for Kiosk {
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

/// Several instances of one application on one database.
pub struct Cluster {
    pub apps: Vec<Application>,
    /// The database's URL, for an instance made apart.
    pub url: String,
    database: Database,
}

/// Where a test's database lives, to delete it afterwards.
enum Database {
    File(String),
    /// The server's URL and the database's name.
    Server(String, String),
}

impl Cluster {
    /// The first instance, for work that any instance could do.
    pub fn app(&self) -> &Application {
        &self.apps[0]
    }

    /// Run `work` on the first instance, as a request to it would.
    pub async fn on<T>(&self, work: impl AsyncFnOnce() -> T) -> T {
        self.apps[0].scope(work).await
    }

    /// Move every instance's clock to `time`, where it stands still.
    pub fn travel_to(&self, time: &str) {
        let at: Timestamp = time
            .parse()
            .expect("a timestamp such as 2026-12-22T09:00:00Z");
        for app in &self.apps {
            app.travel_to(at);
        }
    }

    /// Every result of `work`, run once for each of `n` requests, spread over the servers, all
    /// at once.
    pub async fn race<T: Send + 'static>(
        &self,
        n: usize,
        work: impl Fn(usize) -> Pin<Box<dyn Future<Output = T> + Send>>,
    ) -> Vec<T> {
        let tasks: Vec<_> = (0..n)
            .map(|i| {
                let app = self.apps[i % self.apps.len()].clone();
                let job = work(i);
                tokio::spawn(async move { app.scope(async || job.await).await })
            })
            .collect();
        let mut results = Vec::with_capacity(n);
        for task in tasks {
            results.push(task.await.expect("a request panicked"));
        }
        results
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        match &self.database {
            Database::File(file) => {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{file}{suffix}"));
                }
            }
            // A runtime of its own, as `Drop` can't await, connected to the server's own
            // database, as a database can't be dropped from inside it.
            Database::Server(server, name) => {
                let (server, name) = (server.clone(), name.clone());
                let dropped = std::thread::spawn(move || {
                    let (maintenance, sql) = if server.starts_with("postgres") {
                        (
                            "postgres",
                            format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                        )
                    } else {
                        ("mysql", format!("DROP DATABASE IF EXISTS `{name}`"))
                    };
                    let app = Application::configure()
                        .for_testing(env!("CARGO_MANIFEST_DIR"))
                        .with_env("DATABASE_URL", format!("{server}/{maintenance}"))
                        .create();
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("a runtime to drop the database");
                    runtime.block_on(app.scope(async || {
                        db::default_connection()?
                            .query(db::AssertSqlSafe(sql))
                            .statement()
                            .await
                    }))
                });
                if let Ok(Err(error)) = dropped.join() {
                    eprintln!("couldn't drop the test database: {error}");
                }
            }
        }
    }
}

static DATABASES: AtomicU64 = AtomicU64::new(0);

/// A new database's URL: a file for SQLite, or a database on `TEST_DATABASE_URL`'s server.
fn new_database() -> (String, Database) {
    let name = format!(
        "device_pairing_{}_{}",
        std::process::id(),
        DATABASES.fetch_add(1, Ordering::Relaxed)
    );
    match std::env::var("TEST_DATABASE_URL") {
        Ok(url) => {
            let (server, _) = url
                .rsplit_once('/')
                .expect("TEST_DATABASE_URL names a database");
            (
                format!("{server}/{name}"),
                Database::Server(server.to_owned(), name),
            )
        }
        Err(_) => {
            let file = std::env::temp_dir().join(format!("{name}.sqlite"));
            let file = file.to_string_lossy().into_owned();
            (
                format!("sqlite://{file}?mode=rwc&journal_mode=wal&busy_timeout=20000"),
                Database::File(file),
            )
        }
    }
}

/// The key every instance encrypts with, as servers behind one load balancer share theirs.
pub const APP_KEY: &str = "base64:YWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWE=";

/// An instance on `url` without the package: the cache in the database, and the key and the URL
/// every instance shares.
pub fn base(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url),
            ("DB_MAX_CONNECTIONS", "4"),
            ("APP_KEY", APP_KEY),
            ("APP_URL", "https://housebell.test"),
            ("CACHE_STORE", "database"),
        ])
        .with_migrations(migrations())
}

/// An instance on `url`: the provider with a guard for kids and one for kiosks, and the routes an
/// app would have.
pub fn application(url: &str) -> ApplicationBuilder {
    base(url)
        .with_providers(|providers| {
            providers.add(
                DevicePairingServiceProvider::new()
                    .guard::<Person>()
                    .guard::<Kiosk>(),
            );
        })
        .with_routing(|routing, _| {
            routing.api(|route| {
                route.post("/pair", laravel_device_pairing::claim);
                route
                    .middleware(laravel_device_pairing::authenticate_device::<Person>())
                    .group(|route| {
                        route.get("/me", me);
                        route.delete("/device", sign_out);
                        route
                            .get("/chores", chores)
                            .middleware(CheckDeviceAbilities::new(["chores:read"]));
                        route
                            .get("/rewards", chores)
                            .middleware(CheckForAnyDeviceAbility::new([
                                "rewards:read",
                                "rewards:manage",
                            ]));
                    });
                // The abilities without the guard in front...
                route
                    .get("/unguarded", chores)
                    .middleware(CheckDeviceAbilities::new(["chores:read"]));
                route
                    .get("/kiosk", kiosk)
                    .middleware(laravel_device_pairing::authenticate_device::<Kiosk>());
            });
        })
}

/// `GET /api/me`: the kid and the device.
async fn me(
    Authenticated(person): Authenticated<Person>,
    CurrentDevice(device): CurrentDevice,
) -> Json<Value> {
    Json(json!({ "id": person.id, "name": person.name, "device": device.id }))
}

/// `DELETE /api/device`: sign this device out.
async fn sign_out(CurrentDevice(device): CurrentDevice) -> laravel::Result<()> {
    device.revoke().await?;
    Ok(())
}

async fn chores() -> &'static str {
    "chores"
}

/// `GET /api/kiosk`: the kiosk.
async fn kiosk(Authenticated(kiosk): Authenticated<Kiosk>) -> String {
    kiosk.id
}

/// `n` instances on a new, migrated database.
pub async fn cluster(n: usize) -> Cluster {
    cluster_with(n, |url, _| application(url)).await
}

/// `n` instances on a new, migrated database, each made by `make` from the database's URL and
/// the instance's number.
pub async fn cluster_with(n: usize, make: impl Fn(&str, usize) -> ApplicationBuilder) -> Cluster {
    let (url, database) = new_database();
    let apps: Vec<Application> = (0..n).map(|i| make(&url, i).create()).collect();
    apps[0]
        .command("migrate:fresh --force")
        .await
        .assert_successful();
    Cluster {
        apps,
        url,
        database,
    }
}

/// A new kid.
pub async fn person(name: &str) -> Person {
    create!(Person { name }).await.unwrap()
}

/// A new kiosk.
pub async fn kiosk_named(id: &str) -> Kiosk {
    create!(Kiosk { id, name: id }).await.unwrap()
}

static USERS: AtomicU64 = AtomicU64::new(0);

/// A new parent.
pub async fn user(name: &str) -> User {
    let n = USERS.fetch_add(1, Ordering::Relaxed);
    create!(User {
        name,
        email: format!("{}{n}@example.com", name.to_lowercase()),
    })
    .await
    .unwrap()
}

/// A new device's request from `ip`, as the claim handler gets it.
pub fn request_from(ip: impl Into<IpAddr>) -> Request {
    let mut request = laravel::axum::http::Request::new(Body::empty());
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(ip.into(), 443)));
    Request::from_http(request)
}

/// A new device's request, from the address a test's claims share.
pub fn request() -> Request {
    request_from([192, 0, 2, 1])
}

/// A pairing for `person` with every ability.
pub async fn pairing(person: &Person) -> NewPairing {
    person.pair_device().await.unwrap()
}

/// The package's refusal of `result`, or a panic if it passed or failed otherwise.
pub fn refusal<T>(result: laravel::Result<T>) -> Error {
    let refused = match result {
        Ok(_) => panic!("passed, but should have been refused"),
        Err(refused) => refused,
    };
    Error::from_laravel(&refused)
        .cloned()
        .unwrap_or_else(|| panic!("not the package's error: {refused}"))
}
