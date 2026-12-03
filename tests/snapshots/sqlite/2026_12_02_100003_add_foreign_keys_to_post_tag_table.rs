use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("post_tag", |table| {
            table.foreign("post_id").references("posts", "id").cascade_on_delete().cascade_on_update();
            table.foreign("tag_name").references("tags", "name");
        })
        .await
}
