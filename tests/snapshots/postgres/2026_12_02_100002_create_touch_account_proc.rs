use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(r"CREATE OR REPLACE PROCEDURE public.touch_account(IN account bigint)
 LANGUAGE sql
AS $procedure$UPDATE accounts SET updated_at = now() WHERE id = account$procedure$")
        .unprepared()
        .await?;

    Ok(())
}
