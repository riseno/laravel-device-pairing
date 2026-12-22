use laravel::db::{Driver, Transaction};
use laravel_organization::rls;

/// Row-level security on the kids, and the role the application connects as, which it holds:
/// not a superuser, and without BYPASSRLS. The package's tables are read before the family is
/// known, as Sanctum's are, so they have none.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    rls::enable(tx, "kids").await?;
    if tx.driver() != Driver::Postgres {
        return Ok(());
    }
    // Roles are the server's, and the tests' databases make it at once...
    tx.query(
        "DO $$ BEGIN
            IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'device_pairing_app') THEN
                CREATE ROLE device_pairing_app LOGIN PASSWORD 'password' NOSUPERUSER NOBYPASSRLS;
            END IF;
        EXCEPTION WHEN duplicate_object OR unique_violation THEN
            PERFORM FROM pg_roles WHERE rolname = 'device_pairing_app';
        END $$",
    )
    .statement()
    .await?;
    for grant in [
        "GRANT USAGE ON SCHEMA public TO device_pairing_app",
        "GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO device_pairing_app",
        "GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO device_pairing_app",
    ] {
        tx.query(grant).statement().await?;
    }
    Ok(())
}
