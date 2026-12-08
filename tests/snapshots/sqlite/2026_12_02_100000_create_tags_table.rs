use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("tags", |table| {
            table.string("name").primary();
            table.string("color").default("#ffffff");
        })
        .await
}
