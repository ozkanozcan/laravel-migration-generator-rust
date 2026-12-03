use laravel::db;
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("accounts", |table| {
            table.id();
            table.uuid("uuid").default(db::raw!("gen_random_uuid()")).unique();
            table.string("handle").length(40);
            table.enumeration("plan", ["free", "pro"]).default("free");
            table.jsonb("settings").default("{}");
            table.decimal("balance", 12, 4).default(0);
            table.time_tz("opens_at").precision(0).nullable();
            table.vector("embedding", 3).nullable();
            table.remember_token();
            table.timestamps().precision(0);
            table.soft_deletes().precision(0);
            table.text("handle_lower").stored_as(db::raw!("lower((handle)::text)"));

            table.index("settings").algorithm("gin");
        })
        .await?;

    tx.query(r#"ALTER TABLE "accounts" ADD COLUMN "mood" mood"#)
        .unprepared()
        .await?;

    tx.query(r#"ALTER TABLE "accounts" ADD COLUMN "ip" inet"#)
        .unprepared()
        .await?;

    tx.query(r#"COMMENT ON COLUMN "accounts"."ip" IS 'Last login address'"#)
        .unprepared()
        .await?;

    tx.query(r#"ALTER TABLE "accounts" ADD COLUMN "synced_at" timestamp with time zone DEFAULT now()"#)
        .unprepared()
        .await?;

    tx.query(r#"ALTER TABLE "accounts" ADD COLUMN "tags" text[] NOT NULL DEFAULT '{}'::text[]"#)
        .unprepared()
        .await?;

    tx.schema()
        .alter("accounts", |table| {
            table.index("tags").algorithm("gin");
        })
        .await?;

    tx.query(r"CREATE INDEX accounts_active_handle ON public.accounts USING btree (handle) WHERE (deleted_at IS NULL)")
        .unprepared()
        .await?;

    Ok(())
}
