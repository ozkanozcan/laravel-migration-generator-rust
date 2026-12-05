//! `migrate:generate` on the framework's in-memory SQLite: the generated migrations match the
//! snapshot in `tests/snapshots/sqlite`, and running that snapshot as an application's
//! migrations recreates a schema that generates the same migrations again.
//!
//! Set `UPDATE_SNAPSHOTS=1` to rewrite the snapshot, then touch this file so Cargo recompiles the
//! `migrations!` call.
#![cfg(feature = "laravel")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_migration_generator::MigrationGeneratorServiceProvider;

const SNAPSHOT: &str = "tests/snapshots/sqlite";
const SQUASHED: &str = "tests/snapshots/sqlite_squashed";

/// A schema written as the framework writes SQLite tables, so that recreating it from the
/// migrations gives the same catalog.
const SCHEMA: &[&str] = &[
    "create table \"users\" (\"id\" integer primary key autoincrement not null, \"name\" varchar not null, \
     \"email\" varchar not null, \"email_verified_at\" datetime, \"password\" varchar not null, \
     \"is_admin\" tinyint(1) not null default '0', \"balance\" numeric not null default '0', \"settings\" text, \
     \"code\" varchar default (lower('ABC')), \"created_at\" datetime, \"updated_at\" datetime)",
    "create unique index \"users_email_unique\" on \"users\" (\"email\")",
    "create table \"posts\" (\"id\" integer primary key autoincrement not null, \"user_id\" integer not null, \
     \"title\" varchar not null, \"slug\" varchar not null, \
     \"status\" varchar check (\"status\" in ('draft', 'published')) not null default 'draft', \"body\" text, \
     \"views\" integer not null default '0', \"views_doubled\" integer generated always as (\"views\" * 2) virtual, \
     \"rating\" float, \"score\" double not null default '1.5', \
     \"published_at\" datetime default CURRENT_TIMESTAMP, \"deleted_at\" datetime, \"created_at\" datetime, \
     \"updated_at\" datetime, \
     foreign key(\"user_id\") references \"users\"(\"id\") on delete cascade)",
    "create unique index \"posts_slug_unique\" on \"posts\" (\"slug\")",
    "create index \"posts_user_id_published_at_index\" on \"posts\" (\"user_id\", \"published_at\")",
    "create index \"posts_title_lookup\" on \"posts\" (\"title\")",
    "create index \"posts_lower_title\" on \"posts\" (lower(\"title\"))",
    "create table \"tags\" (\"name\" varchar not null, \"color\" varchar not null default '#ffffff', \
     primary key (\"name\"))",
    "create table \"post_tag\" (\"post_id\" integer not null, \"tag_name\" varchar not null, \
     primary key (\"post_id\", \"tag_name\"), \
     foreign key(\"post_id\") references \"posts\"(\"id\") on delete cascade on update cascade, \
     foreign key(\"tag_name\") references \"tags\"(\"name\"))",
    "create view \"published_posts\" as select \"id\", \"title\" from \"posts\" where \"status\" = 'published'",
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

fn temp_dir(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("lmg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    directory
}

fn read_dir(directory: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    (name, std::fs::read_to_string(entry.path()).unwrap())
                })
                .filter(|(name, _)| name.ends_with(".rs"))
                .collect()
        })
        .unwrap_or_default()
}

async fn generate(app: &Application, name: &str, extra: &[&str]) -> BTreeMap<String, String> {
    let directory = temp_dir(name);
    let mut args = vec![
        "migrate:generate",
        "--path",
        directory.to_str().unwrap(),
        "--date",
        "2026-12-02 10:00:00",
        "--skip-log",
    ];
    args.extend_from_slice(extra);
    app.command_args(args)
        .await
        .assert_successful()
        .assert_error_output_contains("Using connection: app");
    let files = read_dir(&directory);
    std::fs::remove_dir_all(&directory).unwrap();
    files
}

async fn seeded() -> Application {
    let app = configure().create();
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

/// Compare generated files with a snapshot directory, rewriting it first with `UPDATE_SNAPSHOTS`.
fn assert_snapshot(generated: &BTreeMap<String, String>, snapshot: &str, update: bool) {
    let snapshot_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(snapshot);
    if update && std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        let _ = std::fs::remove_dir_all(&snapshot_dir);
        std::fs::create_dir_all(&snapshot_dir).unwrap();
        for (name, contents) in generated {
            std::fs::write(snapshot_dir.join(name), contents).unwrap();
        }
    }
    let expected = read_dir(&snapshot_dir);
    assert!(!expected.is_empty(), "{snapshot} is empty");
    assert_eq!(
        generated.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    for (name, contents) in generated {
        assert_eq!(contents, &expected[name], "{name} differs from {snapshot}");
    }
}

#[laravel::test]
async fn it_generates_the_snapshot_from_an_existing_database() {
    let app = seeded().await;
    assert_snapshot(&generate(&app, "snapshot", &[]).await, SNAPSHOT, true);
}

#[laravel::test]
async fn it_squashes_everything_into_one_guarded_migration() {
    let app = seeded().await;
    assert_snapshot(
        &generate(&app, "squashed", &["--squash", "--with-has-table"]).await,
        SQUASHED,
        true,
    );
}

laravel::db::migrations!(fn snapshot_migrations = "tests/snapshots/sqlite");
laravel::db::migrations!(fn squashed_migrations = "tests/snapshots/sqlite_squashed");

#[laravel::test]
async fn the_generated_migrations_recreate_the_same_schema() {
    let app = configure().with_migrations(snapshot_migrations()).create();
    app.command("migrate").await.assert_successful();

    assert_snapshot(&generate(&app, "roundtrip", &[]).await, SNAPSHOT, false);
}

#[laravel::test]
async fn the_squashed_migration_recreates_the_same_schema() {
    let app = configure().with_migrations(squashed_migrations()).create();
    app.command("migrate").await.assert_successful();

    assert_snapshot(&generate(&app, "squashed-roundtrip", &[]).await, SNAPSHOT, false);
}
