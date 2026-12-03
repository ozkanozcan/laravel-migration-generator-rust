use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(r#"CREATE VIEW "active_accounts" AS SELECT id,
    handle
   FROM accounts
  WHERE (deleted_at IS NULL)"#)
        .unprepared()
        .await?;

    Ok(())
}
