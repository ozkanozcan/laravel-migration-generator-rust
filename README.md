# laravel-migration-generator

> Part of **OzSuite**, open-source packages for Laravel Rust by Özkan Özcan. A community package, not an official Laravel package. See [all OzSuite packages](https://github.com/ozkanozcan/laravel-rust-packages).

Generate [Laravel Rust](https://laravel.com/rust) migrations from an existing SQLite, PostgreSQL, MySQL or MariaDB
database with one command: `migrate:generate`. Tables, columns, defaults, indexes, foreign keys, views and stored
procedures become migration files in the framework's format, ready for `migrate`.

This is the Laravel Rust counterpart of
[kitloong/laravel-migrations-generator](https://github.com/kitloong/laravel-migrations-generator) by Kit Loong Liow,
and keeps its command, its option names and its filename patterns. The Rust code is written from scratch; see
[NOTICE](NOTICE) for the original's license.

> **Beta notice.** Laravel Rust (`laravel-rust` 0.2.x) is in beta and its API may change before 1.0. All framework
> code in this crate lives in the `integration` module behind the `laravel` feature, so a framework change only
> touches that layer. Introspection parsing and code generation do not depend on the framework.

## Installation

```shell
cargo add laravel-migration-generator
```

The default features build the Laravel integration with the SQLite backend. For PostgreSQL or MySQL/MariaDB, pick
the backend your application uses:

```toml
[dependencies]
laravel-migration-generator = { version = "0.1", default-features = false, features = ["laravel", "postgres"] }
```

Register the provider in `src/app.rs`:

```rust
use laravel_migration_generator::MigrationGeneratorServiceProvider;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_providers(|providers| {
            providers.add(MigrationGeneratorServiceProvider);
        })
        // ...
}
```

The generator is a development tool, so you may also register it only in a separate binary or behind a feature of
your application.

## Usage

```shell
laravel migrate:generate
```

For a database with these tables:

```sql
create table users (id bigint unsigned auto_increment primary key, name varchar(255) comment 'comment',
    email varchar(255) unique, email_verified_at timestamp null, password varchar(255),
    remember_token varchar(100), created_at timestamp null, updated_at timestamp null);

create table comments (id bigint unsigned auto_increment primary key, user_id bigint unsigned,
    title varchar(255), comment varchar(255) unique, created_at timestamp null, updated_at timestamp null,
    index comments_user_id_index (user_id),
    constraint comments_user_id_foreign foreign key (user_id) references users (id));
```

it writes `database/migrations/2026_12_02_101500_create_comments_table.rs`. MySQL named the inline `unique` index
after its column, so the migration keeps that name; `--default-index-names` would chain `.unique()` instead:

```rust
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("comments", |table| {
            table.id();
            table.big_integer("user_id").unsigned().nullable().index();
            table.string("title").nullable();
            table.string("comment").nullable();
            table.timestamps().precision(0);

            table.unique("comment").name("comment");
        })
        .await
}
```

`..._create_users_table.rs`, and, one second later so it runs after every table exists,
`2026_12_02_101503_add_foreign_keys_to_comments_table.rs`:

```rust
use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("comments", |table| {
            table.foreign("user_id").references("users", "id");
        })
        .await
}
```

Views and stored procedures become migrations that run their `CREATE` statement. Migrations are forward-only in
Laravel Rust, so the generated files have no `down` part.

Interactively, the command asks whether to record the generated migrations in the `migrations` table, so `migrate`
doesn't run them against the database they came from, and which batch to use (0 by default). Pass `--skip-log` or
`--log-with-batch=0` to answer up front; with `--no-interaction` nothing is recorded.

### Options

| Option | Description |
| --- | --- |
| `[TABLES]` | Tables or views to generate, separated by commas: `users,posts,comments`. |
| `-c, --connection=` | The connection to read, default: the default connection. |
| `-t, --tables=` | Same as the `TABLES` argument. |
| `-i, --ignore=` | Tables or views to leave out, separated by commas. The `migrations` table is always left out. |
| `-p, --path=` | Where to write, relative to the base path, default: `database/migrations`. |
| `--template-path=` | A template with `{{ use }}` and `{{ up }}` placeholders. |
| `--date=` | The migrations' date, such as `2026-12-02 10:30:00`. Views, procedures and foreign keys follow one second apart. Default: now, in UTC. |
| `--table-filename=` | Default `[datetime]_create_[name]_table.rs`. |
| `--view-filename=` | Default `[datetime]_create_[name]_view.rs`. |
| `--proc-filename=` | Default `[datetime]_create_[name]_proc.rs`. |
| `--fk-filename=` | Default `[datetime]_add_foreign_keys_to_[name]_table.rs`. |
| `--log-with-batch=` | Record the migrations in the `migrations` table with this batch, without asking. |
| `--default-index-names` | Don't keep the database's index names. |
| `--default-fk-names` | Don't keep the database's foreign key names. |
| `--use-db-collation` | Keep table and column charsets and collations. |
| `--skip-log` | Don't record the migrations. |
| `--skip-views` | Don't generate views. |
| `--skip-proc` | Don't generate stored procedures. |
| `--skip-foreign-keys` | Don't generate foreign keys. |
| `--squash` | Write everything into one migration, named after the database. |
| `--with-has-table` | Create each table only when `has_table` says it doesn't exist. |

### Configuration

| Variable | Default | PHP config key |
| --- | --- | --- |
| `MIGRATION_GENERATOR_PATH` | `database/migrations` | `migration_target_path` |
| `MIGRATION_GENERATOR_TABLE_FILENAME` | `[datetime]_create_[name]_table.rs` | `filename_pattern.table` |
| `MIGRATION_GENERATOR_VIEW_FILENAME` | `[datetime]_create_[name]_view.rs` | `filename_pattern.view` |
| `MIGRATION_GENERATOR_PROC_FILENAME` | `[datetime]_create_[name]_proc.rs` | `filename_pattern.procedure` |
| `MIGRATION_GENERATOR_FK_FILENAME` | `[datetime]_add_foreign_keys_to_[name]_table.rs` | `filename_pattern.foreign_key` |
| `MIGRATION_GENERATOR_TEMPLATE_PATH` | built-in template | `migration_template_path` |

Override them in `src/app.rs` with `config.section_mut::<MigrationGeneratorConfig>()`. A custom template must keep
the `migrate` function's parameter named `tx`:

```rust
{{ use }}

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
{{ up }}
}
```

## Type mapping

Each column becomes the schema builder method that recreates it: `id`, `increments` and the other `*_increments`,
the integer sizes with `.unsigned()` on MySQL, `string` and `char` with `.length(..)`, the text sizes, `float` with
`.precision(..)`, `double`, `decimal`, `boolean`, `enumeration` (MySQL `enum`, and the check constraint that the
framework writes on PostgreSQL and SQLite), `set`, `json`, `jsonb`, `date`, `date_time`, `time`, `time_tz`,
`timestamp`, `year`, `binary` with `.length(..)` and `.fixed()`, `uuid`, `geometry`, `geography` and `vector`.
`created_at` and `updated_at` merge into `timestamps()`, and `deleted_at` and `remember_token` use their shortcuts.
Defaults, `use_current`, `use_current_on_update`, `virtual_as`, `stored_as`, comments, single-column indexes
(`.unique()`, `.index()`, `.full_text()`, `.spatial_index()`, `.primary()`) and index methods (`.algorithm("gin")`)
carry over.

The schema builder has no method for some types. Those columns are added with raw `ALTER TABLE .. ADD COLUMN` after
the table is created, any index on them follows, and the command lists each one:

| Database | Types added with raw SQL |
| --- | --- |
| PostgreSQL | `timestamp with time zone`, `inet`, `cidr`, `macaddr`, `interval`, `money`, `varchar` without a length, `numeric` without a precision, arrays such as `text[]`, user-defined types (enums, domains; create the type first), PostGIS subtypes such as `geometry(Point,4326)`, `tsvector` |
| MySQL, MariaDB | spatial subtypes (`point`, `linestring`, `polygon`, `multi*`, `geometrycollection`), `tinyblob`, `mediumblob`, `longblob`, `bit(n)` with n > 1 |
| SQLite | declared types outside the usual names, such as `money` |

Other things the command reports instead of carrying over: index prefix lengths and functional indexes on MySQL,
an auto-increment column that is only part of the primary key, and MySQL `timestamp` columns, which the framework's
`timestamp` creates as `datetime`. PostgreSQL expression and partial indexes, and SQLite ones, are recreated with
their own `CREATE INDEX` statement.

## Plain Rust

The core reads catalog rows through the `Database` trait and generates code without the framework:

```rust
use laravel_migration_generator::{
    Column, ColumnType, Driver, Generator, GeneratorOptions, IntegerSize, Schema, Table, write_files,
};

let mut table = Table::new("tags");
table.columns.push(Column::new("id", ColumnType::Integer(IntegerSize::Big)).auto_increment());
table.columns.push(Column::new("name", ColumnType::String(100)));

let mut schema = Schema::new(Driver::Postgres);
schema.tables.push(table);

let generation = Generator::new(GeneratorOptions::now()).generate(&schema)?;
write_files("database/migrations".as_ref(), &generation.files)?;
```

Implement `Database::select` for any client to introspect a live database with `introspect(&mut db, &options)`. In
a Laravel Rust application, `laravel_migration_generator::generate(&connection, &introspect_options, options)` does
both on a framework connection. See `examples/plain.rs` and `examples/app.rs`.

## Feature flags

| Feature | Default | Enables |
| --- | --- | --- |
| `laravel` | yes | The config section, provider, `ConnectionDatabase` and `migrate:generate`. |
| `sqlite` | yes | `laravel` with the framework's SQLite backend. |
| `postgres` | no | `laravel` with the PostgreSQL backend. |
| `mysql` | no | `laravel` with the MySQL and MariaDB backend. |

`--no-default-features` builds only the framework-independent core.

## Differences from the PHP package

- Migrations are Rust files with one forward-only `migrate` function, as Laravel Rust requires.
- SQL Server isn't supported, because Laravel Rust has no SQL Server driver.
- `--skip-vendor` doesn't exist: package migrations are compiled into the binary and have no table list to skip.
- Table prefixes don't apply, because Laravel Rust has none.
- Types without a schema builder method are added with raw SQL, as the PHP package does for user-defined types.

## Testing

```shell
cargo test
cargo test --no-default-features
```

The SQLite tests create a schema in the framework's in-memory database, run `migrate:generate`, compare the output
with the snapshot in `tests/snapshots/sqlite`, then run that snapshot as an application's migrations on a fresh
database and check that generating again gives the same files. MySQL and PostgreSQL introspection is tested on catalog
rows in the form those servers return them; their generated snapshots are compiled against the framework. No external database
is needed.

## OzSuite packages

OzSuite is a family of open-source packages for Laravel Rust, maintained by Özkan Özcan. The full, up-to-date list lives at [ozkanozcan/laravel-rust-packages](https://github.com/ozkanozcan/laravel-rust-packages).

## Support and custom work

This package is built and maintained by [Özkan Özcan](https://ozkanozcan.com). See it running in the
[live demo](https://rustdemo.ozkanozcan.com).

Need a fix sooner, a custom feature, a port of another Laravel package, or a project moved to Laravel Rust?
[Hire me](https://ozkanozcan.com/laravel-rust/?utm_source=github&utm_medium=readme&utm_campaign=laravel-migration-generator-rust): I reply within one working day.

## License

MIT. See [LICENSE](LICENSE). The original PHP package's license is in [NOTICE](NOTICE).
