use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(r#"CREATE VIEW "published_posts" as select "id", "title" from "posts" where "status" = 'published'"#)
        .unprepared()
        .await?;

    Ok(())
}
