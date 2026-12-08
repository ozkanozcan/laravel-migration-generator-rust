use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.query(r"CREATE VIEW `paid_orders` AS select `orders`.`id` AS `id` from `orders` where (`orders`.`paid` = 1)")
        .unprepared()
        .await?;

    Ok(())
}
