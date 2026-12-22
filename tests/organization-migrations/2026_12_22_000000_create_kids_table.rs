use laravel::db::Transaction;

/// A family's kids: no account, a UUID key, as the phone makes it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("kids", |table| {
            table.uuid("id").primary();
            table.big_integer("organization_id");
            table.string("name");
            table.timestamps();
        })
        .await
}
