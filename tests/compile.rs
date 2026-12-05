//! The MySQL and PostgreSQL snapshots of `tests/catalog_rows.rs` compile as Laravel Rust migrations,
//! so every schema builder call the generator writes for those databases exists in the framework.
#![cfg(feature = "laravel")]

laravel::db::migrations!(fn mysql_migrations = "tests/snapshots/mysql");
laravel::db::migrations!(fn postgres_migrations = "tests/snapshots/postgres");

#[test]
fn the_mysql_and_postgres_snapshots_compile_as_migrations() {
    let mut migrations = mysql_migrations();
    migrations.add(postgres_migrations());
    assert_eq!(migrations.by_name().len(), 10);
}
