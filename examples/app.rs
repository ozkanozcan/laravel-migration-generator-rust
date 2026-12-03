//! An application binary with `migrate:generate`. Point `DATABASE_URL` at the database to read,
//! then run the command:
//!
//! ```shell
//! DATABASE_URL=sqlite://legacy.db cargo run --example app -- migrate:generate --skip-log
//! ```

use std::process::ExitCode;

use laravel::Application;
use laravel_migration_generator::MigrationGeneratorServiceProvider;

fn main() -> ExitCode {
    Application::configure()
        .with_providers(|providers| {
            providers.add(MigrationGeneratorServiceProvider);
        })
        .run()
}
