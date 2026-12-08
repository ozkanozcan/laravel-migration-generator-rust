use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("posts", |table| {
            table.foreign("user_id").references("users", "id").cascade_on_delete();
        })
        .await
}
