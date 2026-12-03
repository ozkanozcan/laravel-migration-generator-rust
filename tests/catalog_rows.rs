//! Introspection and generation for MySQL and PostgreSQL, from catalog rows in the form each server's
//! catalog returns them (the queries cast every value to text), through a fake [`Database`] that answers
//! each query with its rows. The generated migrations match the snapshots in
//! `tests/snapshots/{mysql,postgres}`, which `tests/compile.rs` compiles against the framework.
//!
//! Set `UPDATE_SNAPSHOTS=1` to rewrite the snapshots.

use std::collections::BTreeMap;
use std::path::Path;

use laravel_migration_generator::introspect::{mysql, postgres};
use laravel_migration_generator::{
    Database, Driver, Generator, GeneratorOptions, IntrospectOptions, Result, Row, introspect,
};

/// Answers each query with fixed rows, keyed by the SQL and its bindings.
struct Catalog {
    driver: Driver,
    answers: BTreeMap<(String, Vec<String>), Vec<Row>>,
}

impl Catalog {
    fn new(driver: Driver) -> Self {
        Self {
            driver,
            answers: BTreeMap::new(),
        }
    }

    fn answer(&mut self, sql: &str, bindings: &[&str], rows: Vec<Row>) {
        self.answers.insert(
            (
                sql.to_owned(),
                bindings.iter().map(|binding| (*binding).to_owned()).collect(),
            ),
            rows,
        );
    }
}

impl Database for Catalog {
    fn driver(&self) -> Driver {
        self.driver
    }

    async fn select(&mut self, sql: &str, bindings: &[String]) -> Result<Vec<Row>> {
        Ok(self
            .answers
            .get(&(sql.to_owned(), bindings.to_vec()))
            .cloned()
            .unwrap_or_default())
    }
}

/// Rows from a header and string cells, where `~` is NULL.
fn rows(header: &[&str], cells: &[&[&str]]) -> Vec<Row> {
    cells
        .iter()
        .map(|cells| {
            Row::from_pairs(
                header
                    .iter()
                    .copied()
                    .zip(cells.iter().map(|cell| (*cell != "~").then_some(*cell))),
            )
        })
        .collect()
}

fn options() -> GeneratorOptions {
    GeneratorOptions::new(jiff::civil::date(2026, 12, 2).at(10, 0, 0, 0))
}

fn assert_snapshot(files: &[laravel_migration_generator::MigrationFile], snapshot: &str) {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(snapshot);
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        for file in files {
            std::fs::write(directory.join(&file.filename), &file.contents).unwrap();
        }
    }
    let mut expected: Vec<String> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    expected.sort();
    let mut names: Vec<String> = files.iter().map(|file| file.filename.clone()).collect();
    names.sort();
    assert_eq!(names, expected);
    for file in files {
        let snapshot = std::fs::read_to_string(directory.join(&file.filename)).unwrap();
        assert_eq!(file.contents, snapshot, "{} differs from {snapshot}", file.filename);
    }
}

const MYSQL_COLUMNS: &[&str] = &[
    "name",
    "column_type",
    "is_nullable",
    "column_default",
    "extra",
    "comment",
    "collation",
    "charset",
    "generation_expression",
];
const MYSQL_INDEXES: &[&str] = &["name", "columns", "non_unique", "index_type", "sub_part"];
const MYSQL_FOREIGN_KEYS: &[&str] = &[
    "name",
    "columns",
    "foreign_table",
    "foreign_columns",
    "on_update",
    "on_delete",
];

/// A MySQL 8 database `shop` with a `customers` and an `orders` table, a view and a procedure, as
/// `information_schema` describes them. The rows cover the column types, defaults, `extra` flags and
/// index kinds the generator handles.
fn mysql_database() -> Catalog {
    let mut db = Catalog::new(Driver::MySql);
    db.answer(mysql::DATABASE, &[], rows(&["name"], &[&["shop"]]));
    db.answer(
        mysql::TABLES,
        &[],
        rows(
            &["name", "comment", "collation"],
            &[
                &["customers", "People who buy", "utf8mb4_unicode_ci"],
                &["orders", "", "utf8mb4_unicode_ci"],
            ],
        ),
    );

    db.answer(
        mysql::COLUMNS,
        &["customers"],
        rows(
            MYSQL_COLUMNS,
            &[
                &["id", "int unsigned", "NO", "~", "auto_increment", "", "~", "~", ""],
                &["email", "varchar(191)", "NO", "~", "", "", "utf8mb4_bin", "utf8mb4", ""],
                &[
                    "name",
                    "varchar(100)",
                    "NO",
                    "~",
                    "",
                    "Full name",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &[
                    "notes",
                    "mediumtext",
                    "YES",
                    "~",
                    "",
                    "",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &["location", "point", "YES", "~", "", "Where they live", "~", "~", ""],
                &["created_at", "timestamp", "YES", "~", "", "", "~", "~", ""],
                &["updated_at", "timestamp", "YES", "~", "", "", "~", "~", ""],
            ],
        ),
    );
    db.answer(
        mysql::INDEXES,
        &["customers"],
        rows(
            MYSQL_INDEXES,
            &[
                &["PRIMARY", "id", "0", "BTREE", "~"],
                &["customers_email_unique", "email", "0", "BTREE", "~"],
                &["customers_location_index", "location", "1", "SPATIAL", "~"],
            ],
        ),
    );

    db.answer(
        mysql::COLUMNS,
        &["orders"],
        rows(
            MYSQL_COLUMNS,
            &[
                &["id", "bigint", "NO", "~", "auto_increment", "", "~", "~", ""],
                &["customer_id", "int unsigned", "NO", "~", "", "", "~", "~", ""],
                &[
                    "reference",
                    "char(12)",
                    "NO",
                    "~",
                    "",
                    "",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &[
                    "status",
                    "enum('new','paid','shipped')",
                    "NO",
                    "new",
                    "",
                    "",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &[
                    "flags",
                    "set('gift','rush')",
                    "YES",
                    "~",
                    "",
                    "",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &["total", "decimal(10,2) unsigned", "NO", "0.00", "", "", "~", "~", ""],
                &["weight", "float", "YES", "~", "", "", "~", "~", ""],
                &["paid", "tinyint(1)", "NO", "0", "", "", "~", "~", ""],
                &["token", "binary(16)", "YES", "~", "", "", "~", "~", ""],
                &[
                    "placed_at",
                    "datetime(3)",
                    "NO",
                    "CURRENT_TIMESTAMP(3)",
                    "DEFAULT_GENERATED on update CURRENT_TIMESTAMP(3)",
                    "",
                    "~",
                    "~",
                    "",
                ],
                &[
                    "code",
                    "varchar(20)",
                    "YES",
                    "lower(_utf8mb4\\'ABC\\')",
                    "DEFAULT_GENERATED",
                    "",
                    "utf8mb4_unicode_ci",
                    "utf8mb4",
                    "",
                ],
                &[
                    "total_cents",
                    "bigint",
                    "YES",
                    "~",
                    "STORED GENERATED",
                    "",
                    "~",
                    "~",
                    "(`total` * 100)",
                ],
                &["year", "year", "YES", "~", "", "", "~", "~", ""],
                &["meta", "json", "YES", "~", "", "", "~", "~", ""],
            ],
        ),
    );
    db.answer(
        mysql::INDEXES,
        &["orders"],
        rows(
            MYSQL_INDEXES,
            &[
                &["PRIMARY", "id", "0", "BTREE", "~"],
                &["orders_customer_id_foreign", "customer_id", "1", "BTREE", "~"],
                &["orders_reference_status_unique", "reference,status", "0", "BTREE", "~"],
                &["orders_code_hash", "code", "1", "HASH", "~"],
                &["status", "status", "1", "FULLTEXT", "~"],
                &["orders_code_prefix", "code", "1", "BTREE", "4"],
            ],
        ),
    );
    db.answer(
        mysql::FOREIGN_KEYS,
        &["orders"],
        rows(
            MYSQL_FOREIGN_KEYS,
            &[&[
                "orders_customer_id_foreign",
                "customer_id",
                "customers",
                "id",
                "SET DEFAULT",
                "RESTRICT",
            ]],
        ),
    );

    db.answer(
        mysql::VIEWS,
        &[],
        rows(
            &["name", "definition"],
            &[&[
                "paid_orders",
                "select `shop`.`orders`.`id` AS `id` from `shop`.`orders` where (`shop`.`orders`.`paid` = 1)",
            ]],
        ),
    );
    db.answer(mysql::PROCEDURES, &[], rows(&["name"], &[&["archive_orders"]]));
    db.answer(
        &mysql::show_create_procedure("archive_orders"),
        &[],
        rows(
            &["Procedure", "sql_mode", "Create Procedure"],
            &[&[
                "archive_orders",
                "STRICT_TRANS_TABLES",
                "CREATE DEFINER=`root`@`%` PROCEDURE `archive_orders`(in days int)\nBEGIN\n  DELETE FROM orders WHERE placed_at < NOW() - INTERVAL days DAY;\nEND",
            ]],
        ),
    );
    db
}

const PG_COLUMNS: &[&str] = &[
    "name",
    "type_name",
    "typtype",
    "nullable",
    "default_value",
    "generation",
    "generated_kind",
    "identity",
    "comment",
    "collation",
];
const PG_INDEXES: &[&str] = &[
    "name",
    "columns",
    "is_unique",
    "is_primary",
    "method",
    "has_expressions",
    "is_partial",
    "definition",
];

/// A PostgreSQL database `app` with `public.accounts` and `analytics.events`, a view and a procedure,
/// as `pg_catalog` describes them.
fn postgres_database() -> Catalog {
    let mut db = Catalog::new(Driver::Postgres);
    db.answer(postgres::DATABASE, &[], rows(&["name"], &[&["app"]]));
    db.answer(
        postgres::TABLES,
        &[],
        rows(
            &["name", "schema", "is_current", "comment"],
            &[
                &["accounts", "public", "true", "~"],
                &["events", "analytics", "false", "Raw event stream"],
            ],
        ),
    );

    db.answer(
        postgres::COLUMNS,
        &["\"accounts\""],
        rows(
            PG_COLUMNS,
            &[
                &[
                    "id",
                    "bigint",
                    "b",
                    "false",
                    "nextval('accounts_id_seq'::regclass)",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &["uuid", "uuid", "b", "false", "gen_random_uuid()", "~", "", "", "~", "~"],
                &[
                    "handle",
                    "character varying(40)",
                    "b",
                    "false",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "C",
                ],
                &[
                    "plan",
                    "character varying(255)",
                    "b",
                    "false",
                    "'free'::character varying",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &["mood", "mood", "e", "true", "~", "~", "", "", "~", "~"],
                &["settings", "jsonb", "b", "false", "'{}'::jsonb", "~", "", "", "~", "~"],
                &["ip", "inet", "b", "true", "~", "~", "", "", "Last login address", "~"],
                &["balance", "numeric(12,4)", "b", "false", "0", "~", "", "", "~", "~"],
                &[
                    "opens_at",
                    "time(0) with time zone",
                    "b",
                    "true",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &["embedding", "vector(3)", "b", "true", "~", "~", "", "", "~", "~"],
                &[
                    "remember_token",
                    "character varying(100)",
                    "b",
                    "true",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "created_at",
                    "timestamp(0) without time zone",
                    "b",
                    "true",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "updated_at",
                    "timestamp(0) without time zone",
                    "b",
                    "true",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "deleted_at",
                    "timestamp(0) without time zone",
                    "b",
                    "true",
                    "~",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "synced_at",
                    "timestamp with time zone",
                    "b",
                    "true",
                    "now()",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "handle_lower",
                    "text",
                    "b",
                    "true",
                    "~",
                    "lower((handle)::text)",
                    "s",
                    "",
                    "~",
                    "~",
                ],
                &["tags", "text[]", "b", "false", "'{}'::text[]", "~", "", "", "~", "~"],
            ],
        ),
    );
    db.answer(
        postgres::INDEXES,
        &["\"accounts\""],
        rows(
            PG_INDEXES,
            &[
                &["accounts_pkey", "id", "true", "true", "btree", "false", "false", "CREATE UNIQUE INDEX accounts_pkey ON public.accounts USING btree (id)"],
                &["accounts_uuid_unique", "uuid", "true", "false", "btree", "false", "false", "CREATE UNIQUE INDEX accounts_uuid_unique ON public.accounts USING btree (uuid)"],
                &["accounts_settings_index", "settings", "false", "false", "gin", "false", "false", "CREATE INDEX accounts_settings_index ON public.accounts USING gin (settings)"],
                &["accounts_tags_index", "tags", "false", "false", "gin", "false", "false", "CREATE INDEX accounts_tags_index ON public.accounts USING gin (tags)"],
                &["accounts_active_handle", "handle", "false", "false", "btree", "false", "true", "CREATE INDEX accounts_active_handle ON public.accounts USING btree (handle) WHERE (deleted_at IS NULL)"],
            ],
        ),
    );
    db.answer(
        postgres::CHECKS,
        &["\"accounts\""],
        rows(
            &["name", "definition"],
            &[&[
                "accounts_plan_check",
                "CHECK (((plan)::text = ANY ((ARRAY['free'::character varying, 'pro'::character varying])::text[])))",
            ]],
        ),
    );

    db.answer(
        postgres::COLUMNS,
        &["\"analytics\".\"events\""],
        rows(
            PG_COLUMNS,
            &[
                &["id", "integer", "b", "false", "~", "~", "", "a", "~", "~"],
                &["account_id", "bigint", "b", "false", "~", "~", "", "", "~", "~"],
                &["name", "text", "b", "false", "~", "~", "", "", "~", "~"],
                &["payload", "json", "b", "true", "~", "~", "", "", "~", "~"],
                &[
                    "happened_at",
                    "timestamp(6) without time zone",
                    "b",
                    "false",
                    "CURRENT_TIMESTAMP",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &[
                    "score",
                    "double precision",
                    "b",
                    "false",
                    "'0.5'::double precision",
                    "~",
                    "",
                    "",
                    "~",
                    "~",
                ],
                &["ratio", "real", "b", "true", "~", "~", "", "", "~", "~"],
                &["flag", "boolean", "b", "false", "true", "~", "", "", "~", "~"],
                &["pattern", "text", "b", "true", "'{a,b}?'::text", "~", "", "", "~", "~"],
                &["path", "text", "b", "true", "concat('/', 'x?')", "~", "", "", "~", "~"],
            ],
        ),
    );
    db.answer(
        postgres::INDEXES,
        &["\"analytics\".\"events\""],
        rows(
            PG_INDEXES,
            &[
                &["events_pkey", "id", "true", "true", "btree", "false", "false", "~"],
                &[
                    "events_account_id_happened_at_index",
                    "account_id,happened_at",
                    "false",
                    "false",
                    "btree",
                    "false",
                    "false",
                    "~",
                ],
                &[
                    "events_name_hash",
                    "name",
                    "false",
                    "false",
                    "hash",
                    "false",
                    "false",
                    "~",
                ],
            ],
        ),
    );
    db.answer(
        postgres::FOREIGN_KEYS,
        &["\"analytics\".\"events\""],
        rows(
            &[
                "name",
                "columns",
                "foreign_schema",
                "is_current",
                "foreign_table",
                "foreign_columns",
                "on_update",
                "on_delete",
            ],
            &[&[
                "events_account_id_foreign",
                "account_id",
                "public",
                "true",
                "accounts",
                "id",
                "c",
                "n",
            ]],
        ),
    );

    db.answer(
        postgres::VIEWS,
        &[],
        rows(
            &["name", "schema", "is_current", "definition"],
            &[&[
                "active_accounts",
                "public",
                "true",
                " SELECT id,\n    handle\n   FROM accounts\n  WHERE (deleted_at IS NULL);",
            ]],
        ),
    );
    db.answer(
        postgres::PROCEDURES,
        &[],
        rows(
            &["name", "definition"],
            &[&[
                "touch_account",
                "CREATE OR REPLACE PROCEDURE public.touch_account(IN account bigint)\n LANGUAGE sql\nAS $procedure$UPDATE accounts SET updated_at = now() WHERE id = account$procedure$\n",
            ]],
        ),
    );
    db
}

#[tokio::test]
async fn mysql_catalog_rows_generate_the_snapshot() {
    let mut db = mysql_database();
    let schema = introspect(&mut db, &IntrospectOptions::default()).await.unwrap();
    assert_eq!(schema.database.as_deref(), Some("shop"));
    assert_eq!(schema.tables.len(), 2);
    assert_eq!(
        schema.procedures[0].definition.lines().next(),
        Some("CREATE PROCEDURE `archive_orders`(in days int)")
    );

    let mut options = options();
    options.use_db_collation = true;
    let generation = Generator::new(options).generate(&schema).unwrap();
    assert_snapshot(&generation.files, "tests/snapshots/mysql");

    let notes: Vec<String> = generation
        .notes
        .iter()
        .map(|note| format!("{}: {}", note.object, note.message))
        .collect();
    assert!(
        notes
            .iter()
            .any(|note| note.contains("`location` has the type `point`")),
        "{notes:#?}"
    );
    assert!(notes.iter().any(|note| note.contains("prefix length")), "{notes:#?}");
    assert!(
        notes
            .iter()
            .any(|note| note.contains("`created_at` is a MySQL `timestamp`")),
        "{notes:#?}"
    );
}

#[tokio::test]
async fn postgres_catalog_rows_generate_the_snapshot() {
    let mut db = postgres_database();
    let schema = introspect(&mut db, &IntrospectOptions::default()).await.unwrap();
    assert_eq!(schema.tables[1].name, "analytics.events");
    assert_eq!(schema.tables[1].comment.as_deref(), Some("Raw event stream"));

    let generation = Generator::new(options()).generate(&schema).unwrap();
    assert_snapshot(&generation.files, "tests/snapshots/postgres");

    let notes: Vec<String> = generation.notes.iter().map(|note| note.message.clone()).collect();
    assert!(
        notes.iter().any(|note| note.contains("user-defined type `mood`")),
        "{notes:#?}"
    );
    assert!(
        notes.iter().any(|note| note.contains("`timestamp with time zone`")),
        "{notes:#?}"
    );
}

#[tokio::test]
async fn options_filter_tables_views_and_procedures() {
    let mut db = mysql_database();
    let options = IntrospectOptions {
        tables: Some(vec!["orders".into(), "paid_orders".into()]),
        ignore: vec!["paid_orders".into()],
        views: true,
        procedures: false,
        ..IntrospectOptions::default()
    };
    let schema = introspect(&mut db, &options).await.unwrap();
    assert_eq!(
        schema
            .tables
            .iter()
            .map(|table| table.name.as_str())
            .collect::<Vec<_>>(),
        ["orders"]
    );
    assert!(schema.views.is_empty());
    assert!(schema.procedures.is_empty());
}
