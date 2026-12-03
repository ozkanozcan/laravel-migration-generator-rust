use laravel::db;
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("posts", |table| {
            table.id();
            table.integer("user_id");
            table.string("title");
            table.string("slug").unique();
            table.enumeration("status", ["draft", "published"]).default("draft");
            table.text("body").nullable();
            table.integer("views").default(0);
            table.integer("views_doubled").virtual_as(db::raw!("\"views\" * 2"));
            table.float("rating").nullable();
            table.double("score").default(1.5);
            table.timestamp("published_at").nullable().use_current();
            table.soft_deletes();
            table.timestamps();

            table.index("title").name("posts_title_lookup");
            table.index(["user_id", "published_at"]);
        })
        .await?;

    tx.query(r#"CREATE INDEX "posts_lower_title" on "posts" (lower("title"))"#)
        .unprepared()
        .await?;

    Ok(())
}
