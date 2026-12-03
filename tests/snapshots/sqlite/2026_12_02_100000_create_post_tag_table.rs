use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("post_tag", |table| {
            table.integer("post_id");
            table.string("tag_name");

            table.primary(["post_id", "tag_name"]);
        })
        .await
}
