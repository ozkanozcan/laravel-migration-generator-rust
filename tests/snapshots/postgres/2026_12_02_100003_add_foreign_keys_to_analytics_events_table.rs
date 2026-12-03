use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("analytics.events", |table| {
            table.foreign("account_id").references("accounts", "id").name("events_account_id_foreign").null_on_delete().cascade_on_update();
        })
        .await
}
