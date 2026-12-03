use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("customers", |table| {
            table.charset("utf8mb4");
            table.collation("utf8mb4_unicode_ci");
            table.comment("People who buy");

            table.increments("id");
            table.string("email").length(191).charset("utf8mb4").collation("utf8mb4_bin").unique();
            table.string("name").length(100).charset("utf8mb4").collation("utf8mb4_unicode_ci").comment("Full name");
            table.medium_text("notes").charset("utf8mb4").collation("utf8mb4_unicode_ci").nullable();
            table.timestamps().precision(0);
        })
        .await?;

    tx.query(r"ALTER TABLE `customers` ADD COLUMN `location` point COMMENT 'Where they live'")
        .unprepared()
        .await?;

    tx.schema()
        .alter("customers", |table| {
            table.spatial_index("location").name("customers_location_index");
        })
        .await?;

    Ok(())
}
