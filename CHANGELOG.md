# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project follows
[Semantic Versioning](https://semver.org/) (0.x releases may change the API between minor versions).

## [0.3.2] - 2026-12-25

### Changed

- Accept Laravel Rust 0.5 as well as 0.3 to 0.4 (`laravel-rust = ">=0.3, <0.6"`). No code changes; the package builds
  and its tests pass on 0.5.

## [0.3.1] - 2026-12-18

### Changed

- The `laravel` feature now accepts Laravel Rust 0.4 as well as 0.3 (`laravel-rust = ">=0.3, <0.5"`). No code
  changes; the package builds and its tests pass on 0.4.

## [0.3.0] - 2026-12-09

### Changed

- Requires Laravel Rust 0.3 (`laravel-rust = "0.3"`), which replaced sqlx with its own database drivers. The
  integration uses the renamed `laravel::db` types (`Transaction`, `Connection`, `Row`). Applications on Laravel
  Rust 0.2 or older stay on the previous release of this package.
- Generated migrations use the 0.3 names (`laravel::db::Transaction`, `laravel::db::AssertSqlSafe`), so they compile in a
  Laravel Rust 0.3 application.

## [0.2.0] - 2026-12-05

### Changed

- **Breaking:** the `laravel` feature now requires Laravel Rust 0.2 (`laravel-rust = "0.2"`). Laravel Rust
  0.2 changed how embedded migrations are declared, so this release no longer builds against 0.1. Applications
  on Laravel Rust 0.1 stay on the previous release. The framework-independent core is unchanged.

## [0.1.0] - 2026-12-03

### Added

- `migrate:generate`, the Laravel Rust counterpart of `kitloong/laravel-migrations-generator`, with the options
  `[TABLES]`, `--connection`, `--tables`, `--ignore`, `--path`, `--template-path`, `--date`, `--table-filename`,
  `--view-filename`, `--proc-filename`, `--fk-filename`, `--log-with-batch`, `--default-index-names`,
  `--default-fk-names`, `--use-db-collation`, `--skip-log`, `--skip-views`, `--skip-proc`, `--skip-foreign-keys`,
  `--squash` and `--with-has-table`, and the interactive questions about recording the migrations.
- Introspection of SQLite, MySQL, MariaDB and PostgreSQL: columns with types, lengths, precision, nullability,
  defaults, unsigned, auto increment, comments, collations and generated expressions; primary keys, unique, plain,
  full-text and spatial indexes, composite indexes and index methods; foreign keys with their actions; views; and
  MySQL and PostgreSQL stored procedures.
- A generator that writes migrations in the framework's format with the schema builder, merging `timestamps()`,
  `soft_deletes()`, `remember_token()` and `id()`, chaining single-column indexes, and adding columns of types
  without a schema builder method with raw SQL. It reports what it couldn't carry over.
- The `migration_generator` config section, `MigrationGeneratorServiceProvider`, `ConnectionDatabase` and the
  `generate` and `introspect_connection` functions.
- A framework-independent core (`--no-default-features`) with the `Database` trait, the schema model, the generator
  and `write_files`.
- Backend features `sqlite` (default), `postgres` and `mysql`.
