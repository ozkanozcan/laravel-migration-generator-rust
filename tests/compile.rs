//! The MySQL and PostgreSQL snapshots of `tests/catalog_rows.rs` compile as Laravel Rust migrations,
//! so every schema builder call the generator writes for those databases exists in the framework.
#![cfg(feature = "laravel")]

#[test]
fn the_mysql_and_postgres_snapshots_compile_as_migrations() {
    let mut migrations = laravel::db::migrations!("tests/snapshots/mysql");
    migrations.add(laravel::db::migrations!("tests/snapshots/postgres"));
    assert_eq!(migrations.by_name().len(), 10);
}
