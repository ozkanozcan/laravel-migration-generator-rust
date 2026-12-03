use laravel::db;
use laravel::db::AnyTransaction;
use laravel::db::sqlx::AssertSqlSafe;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("analytics.events", |table| {
            table.comment("Raw event stream");

            table.increments("id");
            table.big_integer("account_id");
            table.text("name");
            table.json("payload").nullable();
            table.timestamp("happened_at").use_current();
            table.double("score").default(0.5);
            table.float("ratio").precision(24).nullable();
            table.boolean("flag").default(true);
            table.text("pattern").nullable().default("{a,b}?");
            table.text("path").nullable().default(db::raw!(AssertSqlSafe("concat('/', 'x?')")));

            table.index(["account_id", "happened_at"]).name("events_account_id_happened_at_index");
            table.index("name").name("events_name_hash").algorithm("hash");
        })
        .await
}
