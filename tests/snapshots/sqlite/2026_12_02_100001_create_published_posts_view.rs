use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(r#"CREATE VIEW "published_posts" as select "id", "title" from "posts" where "status" = 'published'"#)
        .unprepared()
        .await?;

    Ok(())
}
