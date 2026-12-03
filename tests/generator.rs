//! The generator's options and edge cases, on schemas built by hand.

use laravel_migration_generator::{
    Column, ColumnType, DefaultValue, Driver, Error, ForeignKey, Generator, GeneratorOptions, Index, IndexKind,
    IntegerSize, MigrationKind, ReferentialAction, Schema, Table, View,
};

fn options() -> GeneratorOptions {
    GeneratorOptions::new(jiff::civil::date(2026, 12, 2).at(9, 15, 30, 0))
}

fn schema() -> Schema {
    let mut users = Table::new("users");
    users.columns = vec![
        Column::new("id", ColumnType::Integer(IntegerSize::Big))
            .unsigned()
            .auto_increment(),
        Column::new("email", ColumnType::String(255)),
        Column::new("team_id", ColumnType::Integer(IntegerSize::Big)).unsigned(),
        Column::new("visits", ColumnType::Integer(IntegerSize::Big)).default(DefaultValue::Integer(5_000_000_000)),
    ];
    users.indexes = vec![
        Index::new("", IndexKind::Primary, &["id"]),
        Index::new("email_lookup", IndexKind::Unique, &["email"]),
        Index::new("users_team_id_email_index", IndexKind::Index, &["team_id", "email"]),
    ];
    let mut team = ForeignKey::new(&["team_id"], "teams", &["id"]);
    team.name = Some("users_team_fk".into());
    team.on_delete = ReferentialAction::SetDefault;
    users.foreign_keys.push(team);

    let mut teams = Table::new("teams");
    teams.columns = vec![
        Column::new("id", ColumnType::Integer(IntegerSize::Big))
            .unsigned()
            .auto_increment(),
    ];

    let mut schema = Schema::new(Driver::MySql);
    schema.database = Some("crm".into());
    schema.tables = vec![teams, users];
    schema.views = vec![View {
        name: "user_emails".into(),
        definition: "CREATE VIEW `user_emails` AS select `email` from `users`".into(),
    }];
    schema
}

fn file<'a>(generation: &'a laravel_migration_generator::Generation, suffix: &str) -> &'a str {
    &generation
        .files
        .iter()
        .find(|file| file.filename.ends_with(suffix))
        .unwrap_or_else(|| panic!("no file ends with {suffix}"))
        .contents
}

#[test]
fn it_keeps_database_names_unless_asked_not_to() {
    let generation = Generator::new(options()).generate(&schema()).unwrap();
    let users = file(&generation, "_create_users_table.rs");
    assert!(users.contains("table.id();"), "{users}");
    assert!(
        users.contains("table.big_integer(\"visits\").default(5000000000_i64);"),
        "{users}"
    );
    assert!(
        users.contains("table.unique(\"email\").name(\"email_lookup\");"),
        "{users}"
    );
    assert!(users.contains("table.index([\"team_id\", \"email\"]);"), "{users}");
    let keys = file(&generation, "_add_foreign_keys_to_users_table.rs");
    assert!(
        keys.contains("table.foreign(\"team_id\").references(\"teams\", \"id\").name(\"users_team_fk\").on_delete(ReferentialAction::SetDefault);"),
        "{keys}"
    );
    assert!(keys.contains("use laravel::db::schema::ReferentialAction;"), "{keys}");

    let mut options = options();
    options.default_index_names = true;
    options.default_fk_names = true;
    let generation = Generator::new(options).generate(&schema()).unwrap();
    let users = file(&generation, "_create_users_table.rs");
    assert!(users.contains("table.string(\"email\").unique();"), "{users}");
    let keys = file(&generation, "_add_foreign_keys_to_users_table.rs");
    assert!(!keys.contains(".name("), "{keys}");
}

#[test]
fn it_dates_each_kind_one_second_apart() {
    let generation = Generator::new(options()).generate(&schema()).unwrap();
    let names: Vec<(&str, MigrationKind)> = generation
        .files
        .iter()
        .map(|file| (file.filename.as_str(), file.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("2026_12_02_091530_create_teams_table.rs", MigrationKind::Table),
            ("2026_12_02_091530_create_users_table.rs", MigrationKind::Table),
            ("2026_12_02_091531_create_user_emails_view.rs", MigrationKind::View),
            (
                "2026_12_02_091533_add_foreign_keys_to_users_table.rs",
                MigrationKind::ForeignKeys
            ),
        ]
    );
    assert_eq!(generation.files[0].name(), "2026_12_02_091530_create_teams_table");

    let mut options = options();
    options.skip_views = true;
    options.skip_procedures = true;
    options.skip_foreign_keys = true;
    let generation = Generator::new(options).generate(&schema()).unwrap();
    assert_eq!(generation.files.len(), 2);
}

#[test]
fn it_squashes_into_one_file_named_after_the_database() {
    let mut options = options();
    options.squash = true;
    let generation = Generator::new(options).generate(&schema()).unwrap();
    assert_eq!(generation.files.len(), 1);
    let squashed = &generation.files[0];
    assert_eq!(squashed.filename, "2026_12_02_091530_create_crm_table.rs");
    assert_eq!(squashed.kind, MigrationKind::Squashed);
    let teams = squashed.contents.find(".create(\"teams\"").unwrap();
    let view = squashed.contents.find("CREATE VIEW").unwrap();
    let keys = squashed.contents.find(".alter(\"users\"").unwrap();
    assert!(teams < view && view < keys);
    assert!(
        squashed.contents.trim_end().ends_with("Ok(())\n}"),
        "{}",
        squashed.contents
    );
}

#[test]
fn it_rejects_bad_patterns_and_templates() {
    let mut options = options();
    options.patterns.table = "[datetime]_[name].php".into();
    assert!(matches!(
        Generator::new(options).generate(&schema()),
        Err(Error::InvalidPattern(_))
    ));

    let mut options = self::options();
    options.template = Some("no placeholder".into());
    assert!(matches!(
        Generator::new(options).generate(&schema()),
        Err(Error::InvalidTemplate)
    ));
}

#[test]
fn it_writes_defaults_as_rust_literals() {
    let mut table = Table::new("settings");
    table.columns = vec![
        Column::new("label", ColumnType::String(255)).default(DefaultValue::Text("say \"hi\"\n".into())),
        Column::new("ratio", ColumnType::Decimal { total: 5, places: 2 }).default(DefaultValue::Float("0.50".into())),
        Column::new("code", ColumnType::String(255)).default(DefaultValue::Float("1.0".into())),
        Column::new("enabled", ColumnType::Boolean).default(DefaultValue::Boolean(true)),
        Column::new("seen", ColumnType::Date).default(DefaultValue::CurrentTimestamp),
        Column::new("stamp", ColumnType::String(255)).default(DefaultValue::CurrentTimestamp),
        Column::new("data", ColumnType::Json).default(DefaultValue::Expression("json_object('a', '{}')".into())),
    ];
    let migration = Generator::new(options()).table_migration(Driver::Sqlite, &table);
    assert!(
        migration.contains(r#"table.string("label").default("say \"hi\"\n");"#),
        "{migration}"
    );
    assert!(
        migration.contains("table.decimal(\"ratio\", 5, 2).default(0.50);"),
        "{migration}"
    );
    assert!(
        migration.contains("table.string(\"code\").default(\"1.0\");"),
        "{migration}"
    );
    assert!(
        migration.contains("table.boolean(\"enabled\").default(true);"),
        "{migration}"
    );
    assert!(migration.contains("table.date(\"seen\").use_current();"), "{migration}");
    assert!(
        migration.contains("table.string(\"stamp\").default(db::raw!(\"CURRENT_TIMESTAMP\"));"),
        "{migration}"
    );
    assert!(
        migration.contains("table.json(\"data\").default(db::raw!(AssertSqlSafe(\"json_object('a', '{}')\")));"),
        "{migration}"
    );
    assert!(
        migration.contains("use laravel::db::sqlx::AssertSqlSafe;"),
        "{migration}"
    );
}
