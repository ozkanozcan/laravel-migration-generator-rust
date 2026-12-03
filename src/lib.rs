//! Generate [Laravel Rust](https://laravel.com/rust) migrations from an existing database: the
//! Laravel Rust counterpart of
//! [kitloong/laravel-migrations-generator](https://github.com/kitloong/laravel-migrations-generator).
//!
//! The crate has two layers:
//!
//! - The **core** does not depend on any framework and compiles with `--no-default-features`.
//!   [`introspect`] reads a SQLite, MySQL, MariaDB or PostgreSQL catalog into the [`model`]
//!   through the [`Database`] trait, [`Generator`] turns a [`Schema`] into migration files in the
//!   framework's format, and [`write_files`] writes them.
//! - The **`laravel` feature** (on by default) adds the integration in [`integration`]: the
//!   `migration_generator` config section, the [`MigrationGeneratorServiceProvider`], a
//!   [`Database`] for framework connections, and the `migrate:generate` command.
//!
//! ```
//! use laravel_migration_generator::{Column, ColumnType, Driver, Generator, GeneratorOptions, Schema, Table};
//!
//! let mut table = Table::new("tags");
//! table.columns.push(Column::new("id", ColumnType::Integer(laravel_migration_generator::IntegerSize::Big)).auto_increment());
//! table.columns.push(Column::new("name", ColumnType::String(100)));
//!
//! let options = GeneratorOptions::new(jiff::civil::date(2026, 12, 2).at(10, 0, 0, 0));
//! let migration = Generator::new(options).table_migration(Driver::Postgres, &table);
//! assert!(migration.contains("table.id();"));
//! assert!(migration.contains("table.string(\"name\").length(100);"));
//! ```

mod error;
pub mod generator;
pub mod introspect;
pub mod model;
pub mod options;
pub mod types;
mod writer;

#[cfg(feature = "laravel")]
pub mod integration;

pub use error::{Error, Result};
pub use generator::{Generation, Generator, MigrationFile, MigrationKind, Note};
pub use introspect::{Database, IntrospectOptions, Row, introspect};
pub use model::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generated, Index, IndexKind, IntegerSize, Procedure,
    ReferentialAction, Schema, Table, TextSize, View,
};
pub use options::{FilenamePatterns, GeneratorOptions, parse_date};
pub use writer::write_files;

#[cfg(feature = "laravel")]
pub use integration::{
    ConnectionDatabase, MigrationGeneratorConfig, MigrationGeneratorServiceProvider, generate, introspect_connection,
};
