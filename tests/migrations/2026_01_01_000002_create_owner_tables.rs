use laravel::db::Transaction;

/// The models devices pair to: parents with an integer key, kids with a UUID, as a phone makes it,
/// and kiosks with a string key.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("people", |table| {
            table.uuid("id").primary();
            table.string("name");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("kiosks", |table| {
            table.string("id").primary();
            table.string("name");
            table.timestamps();
        })
        .await?;
    Ok(())
}
