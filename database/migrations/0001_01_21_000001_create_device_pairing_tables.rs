use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // A code waiting for a device, as its HMAC under APP_KEY: whose model it pairs, by its morph
    // name and its key as text (any key: an integer, a UUID, a string), and with what abilities.
    // A claim spends it by one `DELETE`, so it pairs one device.
    tx.schema()
        .create("device_pairings", |table| {
            table.id();
            table.string("owner_type");
            table.string("owner_id");
            table.big_integer("organization_id").default(0);
            table.string("code_hash").length(64).unique();
            table.json("abilities");
            table.timestamp("expires_at").index();
            table.timestamps();
            table.index(["owner_type", "owner_id"]);
        })
        .await?;
    // A paired device and its token, as the token's SHA-256: the plain token is the device's alone.
    tx.schema()
        .create("device_tokens", |table| {
            table.id();
            table.string("owner_type");
            table.string("owner_id");
            table.big_integer("organization_id").default(0).index();
            table.string("name");
            table.string("model").nullable();
            table.string("token").length(64);
            table.json("abilities");
            table.timestamp("last_used_at").nullable();
            table.timestamps();
            table.index(["owner_type", "owner_id"]);
        })
        .await?;
    Ok(())
}
