use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(r"CREATE PROCEDURE `archive_orders`(in days int)
BEGIN
  DELETE FROM orders WHERE placed_at < NOW() - INTERVAL days DAY;
END")
        .unprepared()
        .await?;

    Ok(())
}
