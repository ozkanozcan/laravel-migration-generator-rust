use laravel::db;
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("orders", |table| {
            table.charset("utf8mb4");
            table.collation("utf8mb4_unicode_ci");

            table.big_integer("id").auto_increment();
            table.integer("customer_id").unsigned();
            table.char("reference").length(12).charset("utf8mb4").collation("utf8mb4_unicode_ci");
            table.enumeration("status", ["new", "paid", "shipped"]).charset("utf8mb4").collation("utf8mb4_unicode_ci").default("new");
            table.set("flags", ["gift", "rush"]).charset("utf8mb4").collation("utf8mb4_unicode_ci").nullable();
            table.decimal("total", 10, 2).default(0.00);
            table.float("weight").precision(24).nullable();
            table.boolean("paid").default(false);
            table.binary("token").length(16).fixed().nullable();
            table.date_time("placed_at").precision(3).use_current().use_current_on_update();
            table.string("code").length(20).charset("utf8mb4").collation("utf8mb4_unicode_ci").nullable().default(db::raw!("lower(_utf8mb4'ABC')"));
            table.big_integer("total_cents").stored_as(db::raw!("(`total` * 100)"));
            table.year("year").nullable();
            table.json("meta").nullable();

            table.index("customer_id").name("orders_customer_id_foreign");
            table.unique(["reference", "status"]);
            table.index("code").name("orders_code_hash").algorithm("hash");
            table.full_text("status").name("status");
            table.index("code").name("orders_code_prefix");
        })
        .await
}
