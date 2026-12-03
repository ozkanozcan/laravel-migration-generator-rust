use laravel::db;
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    if !tx.schema().has_table("post_tag").await? {
        tx.schema()
            .create("post_tag", |table| {
                table.integer("post_id");
                table.string("tag_name");

                table.primary(["post_id", "tag_name"]);
            })
            .await?;
    }

    if !tx.schema().has_table("posts").await? {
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
    }

    if !tx.schema().has_table("tags").await? {
        tx.schema()
            .create("tags", |table| {
                table.string("name").primary();
                table.string("color").default("#ffffff");
            })
            .await?;
    }

    if !tx.schema().has_table("users").await? {
        tx.schema()
            .create("users", |table| {
                table.id();
                table.string("name");
                table.string("email").unique();
                table.timestamp("email_verified_at").nullable();
                table.string("password");
                table.boolean("is_admin").default(false);
                table.decimal("balance", 8, 2).default(0);
                table.text("settings").nullable();
                table.string("code").nullable().default(db::raw!("lower('ABC')"));
                table.timestamps();
            })
            .await?;
    }

    tx.query(r#"CREATE VIEW "published_posts" as select "id", "title" from "posts" where "status" = 'published'"#)
        .unprepared()
        .await?;

    tx.schema()
        .alter("post_tag", |table| {
            table.foreign("post_id").references("posts", "id").cascade_on_delete().cascade_on_update();
            table.foreign("tag_name").references("tags", "name");
        })
        .await?;

    tx.schema()
        .alter("posts", |table| {
            table.foreign("user_id").references("users", "id").cascade_on_delete();
        })
        .await?;

    Ok(())
}
