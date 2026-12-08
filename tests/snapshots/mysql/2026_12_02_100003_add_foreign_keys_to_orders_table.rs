use laravel::db::Transaction;
use laravel::db::schema::ReferentialAction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("orders", |table| {
            table.foreign("customer_id").references("customers", "id").restrict_on_delete().on_update(ReferentialAction::SetDefault);
        })
        .await
}
