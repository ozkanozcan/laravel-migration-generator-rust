use laravel::db;
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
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
        .await
}
