//! The Laravel Rust integration, behind the `laravel` feature.
//!
//! Everything that touches the framework's API lives in this module so beta changes stay local:
//! the `migration_generator` config section, the [`MigrationGeneratorServiceProvider`], the
//! [`ConnectionDatabase`] that runs introspection on a framework connection, and the
//! `migrate:generate` command.

mod command;
mod config;
mod database;
mod provider;

pub use command::migrate_generate;
pub use config::MigrationGeneratorConfig;
pub use database::{ConnectionDatabase, generate, introspect_connection};
pub use provider::MigrationGeneratorServiceProvider;
