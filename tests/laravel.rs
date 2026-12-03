//! The Laravel Rust integration: provider, config section, the `migrate:generate` options, and
//! the programmatic API, on the framework's in-memory SQLite.
#![cfg(feature = "laravel")]

use std::path::PathBuf;

use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_migration_generator::{
    GeneratorOptions, IntrospectOptions, MigrationGeneratorConfig, MigrationGeneratorServiceProvider, MigrationKind,
};

const SCHEMA: &[&str] = &[
    "create table \"users\" (\"id\" integer primary key autoincrement not null, \"email\" varchar not null)",
    "create unique index \"users_email_unique\" on \"users\" (\"email\")",
    "create table \"logs\" (\"message\" text not null)",
    "create view \"emails\" as select \"email\" from \"users\"",
];

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(MigrationGeneratorServiceProvider);
        })
        .with_config(|config, _| {
            let mut connection = ConnectionConfig::new("sqlite::memory:");
            connection.max_connections = 1;
            config.database.default = "app".into();
            config.database.add_connection("app", connection);
        })
}

async fn seeded(builder: ApplicationBuilder) -> Application {
    let app = builder.create();
    app.scope(async || {
        let connection = db::default_connection()?;
        for sql in SCHEMA {
            connection.query(*sql).unprepared().await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    app
}

/// A fresh directory for one test's output.
fn directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("lmg-laravel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    directory
}

fn files(directory: &PathBuf) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[laravel::test]
async fn the_config_section_reads_the_environment() {
    let app = configure().create();
    let section = app.config().section::<MigrationGeneratorConfig>().clone();
    assert_eq!(section.path, "database/migrations");
    assert_eq!(
        section.patterns(),
        laravel_migration_generator::FilenamePatterns::default()
    );
    assert_eq!(section.template_path, None);

    let app = configure()
        .with_envs([
            ("MIGRATION_GENERATOR_PATH", "database/generated"),
            ("MIGRATION_GENERATOR_FK_FILENAME", "[datetime]_fk_[name].rs"),
        ])
        .create();
    let section = app.config().section::<MigrationGeneratorConfig>().clone();
    assert_eq!(section.path, "database/generated");
    assert_eq!(section.foreign_key_filename, "[datetime]_fk_[name].rs");
}

#[laravel::test]
async fn it_filters_tables_and_applies_naming_options() {
    let app = seeded(configure()).await;
    let output = directory("filters");
    app.command_args([
        "migrate:generate",
        "users,logs,emails",
        "--ignore=logs",
        "--skip-views",
        "--default-index-names",
        "--table-filename=[datetime]_make_[name].rs",
        "--date=2026-12-02",
        "--skip-log",
        "--path",
        output.to_str().unwrap(),
    ])
    .await
    .assert_successful()
    .assert_error_output_contains("Generating migrations for: users");

    assert_eq!(files(&output), ["2026_12_02_000000_make_users.rs"]);
    let users = std::fs::read_to_string(output.join("2026_12_02_000000_make_users.rs")).unwrap();
    assert!(users.contains("table.string(\"email\").unique();"), "{users}");
    std::fs::remove_dir_all(&output).unwrap();

    let output = directory("tables-option");
    app.command_args([
        "migrate:generate",
        "-t",
        "logs",
        "--skip-log",
        "--path",
        output.to_str().unwrap(),
    ])
    .await
    .assert_successful();
    let names = files(&output);
    assert_eq!(names.len(), 1);
    assert!(names[0].ends_with("_create_logs_table.rs"), "{names:?}");
    std::fs::remove_dir_all(&output).unwrap();
}

#[laravel::test]
async fn it_records_the_migrations_with_a_batch() {
    let app = seeded(configure()).await;
    let output = directory("log");
    app.command_args([
        "migrate:generate",
        "--log-with-batch=0",
        "--date=2026-12-02 08:00:00",
        "--path",
        output.to_str().unwrap(),
    ])
    .await
    .assert_successful()
    .assert_error_output_contains("Recorded 3 migrations in batch 0.");

    let recorded = app
        .scope(async || {
            let rows = db::default_connection()?
                .query("select migration, batch from migrations order by migration")
                .select()
                .await?;
            rows.iter()
                .map(|row| Ok((row.try_get::<String>("migration")?, row.try_get::<i64>("batch")?)))
                .collect::<laravel::Result<Vec<_>>>()
        })
        .await
        .unwrap();
    assert_eq!(
        recorded,
        [
            ("2026_12_02_080000_create_logs_table".to_owned(), 0),
            ("2026_12_02_080000_create_users_table".to_owned(), 0),
            ("2026_12_02_080001_create_emails_view".to_owned(), 0),
        ]
    );
    std::fs::remove_dir_all(&output).unwrap();

    // The `migrations` table itself is never generated.
    let output = directory("log-again");
    app.command_args(["migrate:generate", "--skip-log", "--path", output.to_str().unwrap()])
        .await
        .assert_successful();
    assert!(
        files(&output)
            .iter()
            .all(|name| !name.contains("create_migrations_table"))
    );
    std::fs::remove_dir_all(&output).unwrap();
}

#[laravel::test]
async fn it_uses_a_custom_template() {
    let app = seeded(configure()).await;
    let output = directory("template");
    std::fs::create_dir_all(&output).unwrap();
    let template = output.join("template.stub");
    std::fs::write(
        &template,
        "// Generated from the legacy database.\n{{ use }}\n\npub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {\n{{ up }}\n}\n",
    )
    .unwrap();
    app.command_args([
        "migrate:generate",
        "--tables=logs",
        "--skip-log",
        "--template-path",
        template.to_str().unwrap(),
        "--path",
        output.to_str().unwrap(),
    ])
    .await
    .assert_successful();
    let migration = files(&output).into_iter().find(|name| name.ends_with(".rs")).unwrap();
    let contents = std::fs::read_to_string(output.join(migration)).unwrap();
    assert!(
        contents.starts_with("// Generated from the legacy database.\nuse laravel::db::AnyTransaction;"),
        "{contents}"
    );
    std::fs::remove_dir_all(&output).unwrap();
}

#[laravel::test]
async fn it_rejects_bad_options() {
    let app = seeded(configure()).await;
    app.command("migrate:generate --date=tomorrowish --skip-log")
        .await
        .assert_failed();
    app.command("migrate:generate --view-filename=[datetime]_[name].php --skip-log")
        .await
        .assert_failed();
    app.command("migrate:generate --connection=missing --skip-log")
        .await
        .assert_failed();
}

#[laravel::test]
async fn the_programmatic_api_generates_without_writing() {
    let app = seeded(configure()).await;
    let generation = app
        .scope(async || {
            let connection = db::default_connection()?;
            let options = GeneratorOptions::new(jiff::civil::date(2026, 12, 2).at(0, 0, 0, 0));
            Ok::<_, laravel::Error>(
                laravel_migration_generator::generate(&connection, &IntrospectOptions::default(), options).await?,
            )
        })
        .await
        .unwrap();
    let kinds: Vec<MigrationKind> = generation.files.iter().map(|file| file.kind).collect();
    assert_eq!(kinds, [MigrationKind::Table, MigrationKind::Table, MigrationKind::View]);
    assert_eq!(generation.files[2].object, "emails");
}
