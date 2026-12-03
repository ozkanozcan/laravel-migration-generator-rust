//! MySQL and MariaDB introspection, from `information_schema` and `SHOW CREATE PROCEDURE`.
//!
//! The queries read the connection's current database. Every value is cast to `char`, because
//! some `information_schema` columns are binary strings on MySQL 8.

use super::{Database, IntrospectOptions, Row, fit_default, is_current_time, number};
use crate::error::Result;
use crate::model::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generated, Index, IndexKind, Procedure, ReferentialAction,
    Schema, Table, TextSize, View,
};
use crate::types::{map_type, unquote_literal};

/// The current database's name.
pub const DATABASE: &str = "select cast(database() as char) as name";

/// The base tables of the current database.
pub const TABLES: &str = "select cast(table_name as char) as name, cast(table_comment as char) as comment, \
     cast(table_collation as char) as collation from information_schema.tables \
     where table_schema = database() and table_type in ('BASE TABLE', 'SYSTEM VERSIONED') order by table_name";

/// A table's columns. Binds the table name.
pub const COLUMNS: &str = "select cast(column_name as char) as name, cast(column_type as char) as column_type, \
     cast(is_nullable as char) as is_nullable, cast(column_default as char) as column_default, \
     cast(extra as char) as extra, cast(column_comment as char) as comment, cast(collation_name as char) as collation, \
     cast(character_set_name as char) as charset, cast(generation_expression as char) as generation_expression \
     from information_schema.columns where table_schema = database() and table_name = ? order by ordinal_position";

/// A table's indexes, one row per index. Binds the table name.
pub const INDEXES: &str = "select cast(index_name as char) as name, \
     cast(group_concat(coalesce(column_name, '') order by seq_in_index separator ',') as char) as columns, \
     cast(min(non_unique) as char) as non_unique, cast(max(index_type) as char) as index_type, \
     cast(max(sub_part) as char) as sub_part from information_schema.statistics \
     where table_schema = database() and table_name = ? group by index_name order by index_name";

/// A table's foreign keys, one row per constraint. Binds the table name.
pub const FOREIGN_KEYS: &str = "select cast(kc.constraint_name as char) as name, \
     cast(group_concat(kc.column_name order by kc.ordinal_position separator ',') as char) as columns, \
     cast(kc.referenced_table_name as char) as foreign_table, \
     cast(group_concat(kc.referenced_column_name order by kc.ordinal_position separator ',') as char) as foreign_columns, \
     cast(rc.update_rule as char) as on_update, cast(rc.delete_rule as char) as on_delete \
     from information_schema.key_column_usage kc join information_schema.referential_constraints rc \
     on rc.constraint_schema = kc.constraint_schema and rc.constraint_name = kc.constraint_name \
     where kc.table_schema = database() and kc.table_name = ? and kc.referenced_table_name is not null \
     group by kc.constraint_name, kc.referenced_table_name, rc.update_rule, rc.delete_rule order by kc.constraint_name";

/// A MariaDB table's check constraints, which hold `json_valid` for `json` columns. Binds the
/// table name.
pub const MARIADB_CHECKS: &str = "select cast(constraint_name as char) as name, cast(check_clause as char) as clause \
     from information_schema.check_constraints where constraint_schema = database() and table_name = ?";

/// The views of the current database.
pub const VIEWS: &str = "select cast(table_name as char) as name, cast(view_definition as char) as definition \
     from information_schema.views where table_schema = database() order by table_name";

/// The stored procedures of the current database.
pub const PROCEDURES: &str = "select cast(routine_name as char) as name from information_schema.routines \
     where routine_schema = database() and routine_type = 'PROCEDURE' order by routine_name";

/// The statement that reads a procedure's `CREATE PROCEDURE`.
#[must_use]
pub fn show_create_procedure(name: &str) -> String {
    format!("show create procedure {}", Driver::MySql.quote(name))
}

pub(super) async fn introspect<D: Database>(db: &mut D, options: &IntrospectOptions) -> Result<Schema> {
    let driver = db.driver();
    let mariadb = driver == Driver::MariaDb;
    let mut schema = Schema::new(driver);
    schema.database = db
        .select(DATABASE, &[])
        .await?
        .first()
        .and_then(|row| row.non_empty("name"));

    for row in db.select(TABLES, &[]).await? {
        let name = row.text("name")?;
        if !options.selects(&name) {
            continue;
        }
        let binding = [name.clone()];
        let columns = db.select(COLUMNS, &binding).await?;
        let indexes = db.select(INDEXES, &binding).await?;
        let foreign_keys = db.select(FOREIGN_KEYS, &binding).await?;
        let checks = if mariadb {
            db.select(MARIADB_CHECKS, &binding).await?
        } else {
            Vec::new()
        };
        schema
            .tables
            .push(table(&row, mariadb, &columns, &indexes, &foreign_keys, &checks)?);
    }

    if options.views {
        for row in db.select(VIEWS, &[]).await? {
            let name = row.text("name")?;
            if options.selects(&name) {
                let definition = row.get("definition").unwrap_or_default();
                schema.views.push(view(&name, definition, schema.database.as_deref()));
            }
        }
    }

    if options.procedures {
        for row in db.select(PROCEDURES, &[]).await? {
            let name = row.text("name")?;
            let created = db.select(&show_create_procedure(&name), &[]).await?;
            if let Some(statement) = created.first().and_then(|row| row.non_empty("create procedure")) {
                schema.procedures.push(Procedure {
                    name,
                    definition: without_definer(&statement),
                });
            }
        }
    }

    Ok(schema)
}

/// Build a table from a row of [`TABLES`] and the rows of [`COLUMNS`], [`INDEXES`],
/// [`FOREIGN_KEYS`] and, on MariaDB, [`MARIADB_CHECKS`].
///
/// # Errors
///
/// Returns an error when a row lacks a column that the queries select.
pub fn table(
    table_row: &Row,
    mariadb: bool,
    columns: &[Row],
    indexes: &[Row],
    foreign_keys: &[Row],
    checks: &[Row],
) -> Result<Table> {
    let mut table = Table::new(table_row.text("name")?);
    table.comment = table_row.non_empty("comment");
    table.collation = table_row.non_empty("collation");

    for row in columns {
        let mut column = column(row, mariadb)?;
        if mariadb && column.kind == ColumnType::Text(TextSize::Long) && is_json_checked(&column.name, checks) {
            column.kind = ColumnType::Json;
        }
        table.columns.push(column);
    }

    for row in indexes {
        let name = row.text("name")?;
        let columns: Vec<String> = row
            .get("columns")
            .unwrap_or_default()
            .split(',')
            .map(str::to_owned)
            .collect();
        if columns.iter().any(String::is_empty) {
            table
                .notes
                .push(format!("index `{name}` is a functional index and was skipped"));
            continue;
        }
        if row.non_empty("sub_part").is_some() {
            table.notes.push(format!(
                "index `{name}` has a prefix length, which the schema builder can't set; it indexes whole columns"
            ));
        }
        let index_type = row.get("index_type").unwrap_or("BTREE").to_ascii_uppercase();
        let kind = if name == "PRIMARY" {
            IndexKind::Primary
        } else if index_type == "FULLTEXT" {
            IndexKind::FullText
        } else if index_type == "SPATIAL" {
            IndexKind::Spatial
        } else if row.get("non_unique") == Some("0") {
            IndexKind::Unique
        } else {
            IndexKind::Index
        };
        table.indexes.push(Index {
            name: if kind == IndexKind::Primary {
                String::new()
            } else {
                name
            },
            columns,
            kind,
            algorithm: (index_type == "HASH").then(|| "hash".to_owned()),
        });
    }

    for row in foreign_keys {
        table.foreign_keys.push(foreign_key(row)?);
    }

    Ok(table)
}

/// Build a column from a row of [`COLUMNS`].
///
/// # Errors
///
/// Returns an error when the row has no name or type.
pub fn column(row: &Row, mariadb: bool) -> Result<Column> {
    let column_type = row.text("column_type")?;
    let (kind, unsigned) = map_type(if mariadb { Driver::MariaDb } else { Driver::MySql }, &column_type);
    let extra = row.get("extra").unwrap_or_default().to_ascii_lowercase();
    let mut column = Column::new(row.text("name")?, kind);
    column.db_type = column_type;
    column.unsigned = unsigned && column.kind.is_integer();
    column.nullable = row
        .get("is_nullable")
        .is_some_and(|value| value.eq_ignore_ascii_case("yes"));
    column.auto_increment = extra.contains("auto_increment");
    column.on_update_current = extra.contains("on update current_timestamp");
    column.comment = row.non_empty("comment");
    column.collation = row.non_empty("collation");
    column.charset = row.non_empty("charset");
    column.raw_default = row.get("column_default").map(str::to_owned);

    let expression = row
        .non_empty("generation_expression")
        .map(|expression| unescape(&expression));
    column.generated = match expression {
        Some(expression) if extra.contains("virtual generated") => Some(Generated::Virtual(expression)),
        Some(expression) if extra.contains("stored generated") || extra.contains("persistent generated") => {
            Some(Generated::Stored(expression))
        }
        _ => None,
    };
    if column.generated.is_none() {
        column.default = column
            .raw_default
            .as_deref()
            .and_then(|raw| parse_default(raw, &extra, mariadb))
            .map(|value| fit_default(&column.kind, value));
    }
    Ok(column)
}

/// Parse a MySQL or MariaDB `column_default`, given the column's `extra`.
///
/// MySQL reports a literal default without quotes and marks an expression default with
/// `DEFAULT_GENERATED`. MariaDB quotes literal text, reports `NULL` for no default, and reports
/// expressions as written.
#[must_use]
pub fn parse_default(raw: &str, extra: &str, mariadb: bool) -> Option<DefaultValue> {
    let trimmed = raw.trim();
    if mariadb {
        if trimmed.eq_ignore_ascii_case("null") {
            return None;
        }
        if let Some(text) = unquote_literal(trimmed) {
            return Some(DefaultValue::Text(unescape_backslashes(&text)));
        }
        if let Some(value) = number(trimmed) {
            return Some(value);
        }
        if is_current_time(trimmed) && !trimmed.contains('\'') {
            return Some(DefaultValue::CurrentTimestamp);
        }
        return Some(DefaultValue::Expression(trimmed.to_owned()));
    }
    if extra.to_ascii_lowercase().contains("default_generated") {
        if is_current_time(trimmed) && !trimmed.contains('\'') {
            return Some(DefaultValue::CurrentTimestamp);
        }
        return Some(DefaultValue::Expression(unescape(trimmed)));
    }
    if is_current_time(trimmed) && !trimmed.contains('\'') {
        return Some(DefaultValue::CurrentTimestamp);
    }
    Some(DefaultValue::Text(raw.to_owned()))
}

/// MySQL 8 writes `'` in expressions as `\'`.
fn unescape(expression: &str) -> String {
    expression.replace("\\'", "'")
}

fn unescape_backslashes(text: &str) -> String {
    let mut value = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            value.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => value.push('\n'),
            Some('r') => value.push('\r'),
            Some('t') => value.push('\t'),
            Some('0') => value.push('\0'),
            Some('Z') => value.push('\u{1a}'),
            Some('b') => value.push('\u{8}'),
            Some(other) => value.push(other),
            None => value.push('\\'),
        }
    }
    value
}

fn is_json_checked(column: &str, checks: &[Row]) -> bool {
    let needle = format!("json_valid(`{column}`)");
    checks
        .iter()
        .filter_map(|row| row.get("clause"))
        .any(|clause| clause.to_ascii_lowercase().replace(' ', "") == needle.to_ascii_lowercase())
}

fn foreign_key(row: &Row) -> Result<ForeignKey> {
    let list = |column: &str| -> Result<Vec<String>> { Ok(row.text(column)?.split(',').map(str::to_owned).collect()) };
    Ok(ForeignKey {
        name: row.non_empty("name"),
        columns: list("columns")?,
        foreign_table: row.text("foreign_table")?,
        foreign_columns: list("foreign_columns")?,
        on_update: ReferentialAction::parse(row.get("on_update").unwrap_or_default())
            .unwrap_or(ReferentialAction::NoAction),
        on_delete: ReferentialAction::parse(row.get("on_delete").unwrap_or_default())
            .unwrap_or(ReferentialAction::NoAction),
    })
}

/// Build a view's `CREATE VIEW` from its `view_definition`, without the current database's name,
/// which MySQL writes before every table and column.
#[must_use]
pub fn view(name: &str, definition: &str, database: Option<&str>) -> View {
    let definition = match database {
        Some(database) => definition.replace(&format!("{}.", Driver::MySql.quote(database)), ""),
        None => definition.to_owned(),
    };
    View {
        name: name.to_owned(),
        definition: format!("CREATE VIEW {} AS {}", Driver::MySql.quote(name), definition.trim()),
    }
}

/// Drop the `DEFINER=..` clause of `SHOW CREATE PROCEDURE`, so the procedure belongs to whoever
/// runs the migration.
#[must_use]
pub fn without_definer(statement: &str) -> String {
    let lower = statement.to_ascii_lowercase();
    match (lower.find("definer="), lower.find(" procedure ")) {
        (Some(definer), Some(procedure)) if definer < procedure => {
            format!("{}{}", statement[..definer].trim_end(), &statement[procedure..])
        }
        _ => statement.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::IntegerSize;

    fn row(pairs: &[(&str, Option<&str>)]) -> Row {
        Row::from_pairs(pairs.iter().copied())
    }

    fn column_row(name: &str, column_type: &str, nullable: &str, default: Option<&str>, extra: &str) -> Row {
        row(&[
            ("name", Some(name)),
            ("column_type", Some(column_type)),
            ("is_nullable", Some(nullable)),
            ("column_default", default),
            ("extra", Some(extra)),
            ("comment", Some("")),
            ("collation", None),
            ("charset", None),
            ("generation_expression", Some("")),
        ])
    }

    // Rows in the form MySQL 8 `information_schema` returns them for:
    // create table orders (id bigint unsigned auto_increment primary key, status enum('new','paid') not null
    // default 'new', total decimal(10,2) not null default '0.00', paid tinyint(1) not null default '0',
    // placed_at timestamp null default current_timestamp on update current_timestamp, code varchar(20)
    // default (lower('ABC')), customer_id bigint unsigned not null, fulltext (status), unique key
    // orders_code_unique (code), constraint orders_customer_id_foreign foreign key (customer_id) references
    // customers (id) on delete cascade) comment 'Orders';
    #[test]
    fn builds_a_table_from_information_schema_rows() {
        let table_row = row(&[
            ("name", Some("orders")),
            ("comment", Some("Orders")),
            ("collation", Some("utf8mb4_0900_ai_ci")),
        ]);
        let columns = [
            column_row("id", "bigint unsigned", "NO", None, "auto_increment"),
            column_row("status", "enum('new','paid')", "NO", Some("new"), ""),
            column_row("total", "decimal(10,2)", "NO", Some("0.00"), ""),
            column_row("paid", "tinyint(1)", "NO", Some("0"), ""),
            column_row(
                "placed_at",
                "timestamp",
                "YES",
                Some("CURRENT_TIMESTAMP"),
                "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
            ),
            column_row(
                "code",
                "varchar(20)",
                "YES",
                Some("lower(_utf8mb4\\'ABC\\')"),
                "DEFAULT_GENERATED",
            ),
            column_row("customer_id", "bigint unsigned", "NO", None, ""),
        ];
        let indexes = [
            row(&[
                ("name", Some("PRIMARY")),
                ("columns", Some("id")),
                ("non_unique", Some("0")),
                ("index_type", Some("BTREE")),
                ("sub_part", None),
            ]),
            row(&[
                ("name", Some("status")),
                ("columns", Some("status")),
                ("non_unique", Some("1")),
                ("index_type", Some("FULLTEXT")),
                ("sub_part", None),
            ]),
            row(&[
                ("name", Some("orders_code_unique")),
                ("columns", Some("code")),
                ("non_unique", Some("0")),
                ("index_type", Some("BTREE")),
                ("sub_part", None),
            ]),
            row(&[
                ("name", Some("orders_customer_id_foreign")),
                ("columns", Some("customer_id")),
                ("non_unique", Some("1")),
                ("index_type", Some("BTREE")),
                ("sub_part", None),
            ]),
        ];
        let foreign_keys = [row(&[
            ("name", Some("orders_customer_id_foreign")),
            ("columns", Some("customer_id")),
            ("foreign_table", Some("customers")),
            ("foreign_columns", Some("id")),
            ("on_update", Some("NO ACTION")),
            ("on_delete", Some("CASCADE")),
        ])];

        let table = table(&table_row, false, &columns, &indexes, &foreign_keys, &[]).unwrap();
        assert_eq!(table.comment.as_deref(), Some("Orders"));

        let id = table.column("id").unwrap();
        assert_eq!(id.kind, ColumnType::Integer(IntegerSize::Big));
        assert!(id.unsigned && id.auto_increment);

        let status = table.column("status").unwrap();
        assert_eq!(status.kind, ColumnType::Enum(vec!["new".into(), "paid".into()]));
        assert_eq!(status.default, Some(DefaultValue::Text("new".into())));
        assert_eq!(
            table.column("total").unwrap().default,
            Some(DefaultValue::Float("0.00".into()))
        );
        assert_eq!(
            table.column("paid").unwrap().default,
            Some(DefaultValue::Boolean(false))
        );

        let placed_at = table.column("placed_at").unwrap();
        assert_eq!(placed_at.kind, ColumnType::Timestamp(Some(0)));
        assert_eq!(placed_at.default, Some(DefaultValue::CurrentTimestamp));
        assert!(placed_at.on_update_current && placed_at.nullable);

        let code = table.column("code").unwrap();
        assert_eq!(
            code.default,
            Some(DefaultValue::Expression("lower(_utf8mb4'ABC')".into()))
        );

        assert_eq!(table.primary_key().unwrap().columns, ["id"]);
        assert!(
            table
                .indexes
                .iter()
                .any(|index| index.kind == IndexKind::FullText && index.columns == ["status"])
        );
        let foreign = &table.foreign_keys[0];
        assert_eq!(foreign.name.as_deref(), Some("orders_customer_id_foreign"));
        assert_eq!(foreign.on_delete, ReferentialAction::Cascade);
        assert_eq!(foreign.on_update, ReferentialAction::NoAction);
    }

    #[test]
    fn reads_mariadb_defaults_and_json() {
        assert_eq!(parse_default("NULL", "", true), None);
        assert_eq!(
            parse_default("'it''s'", "", true),
            Some(DefaultValue::Text("it's".into()))
        );
        assert_eq!(
            parse_default("current_timestamp()", "", true),
            Some(DefaultValue::CurrentTimestamp)
        );
        assert_eq!(parse_default("5", "", true), Some(DefaultValue::Integer(5)));

        let checks = [row(&[
            ("name", Some("settings")),
            ("clause", Some("json_valid(`settings`)")),
        ])];
        let table_row = row(&[("name", Some("users"))]);
        let columns = [column_row("settings", "longtext", "YES", Some("NULL"), "")];
        let table = table(&table_row, true, &columns, &[], &[], &checks).unwrap();
        let settings = table.column("settings").unwrap();
        assert_eq!(settings.kind, ColumnType::Json);
        assert_eq!(settings.default, None);
    }

    #[test]
    fn reads_generated_columns() {
        let mut generated = column_row("full_name", "varchar(255)", "YES", None, "VIRTUAL GENERATED");
        generated.insert(
            "generation_expression",
            Some("concat(`first`,_utf8mb4\\' \\',`last`)".into()),
        );
        let column = column(&generated, false).unwrap();
        assert_eq!(
            column.generated,
            Some(Generated::Virtual("concat(`first`,_utf8mb4' ',`last`)".into()))
        );
    }

    #[test]
    fn cleans_views_and_procedures() {
        let view = view(
            "active",
            "select `shop`.`users`.`id` AS `id` from `shop`.`users`",
            Some("shop"),
        );
        assert_eq!(
            view.definition,
            "CREATE VIEW `active` AS select `users`.`id` AS `id` from `users`"
        );
        assert_eq!(
            without_definer("CREATE DEFINER=`root`@`%` PROCEDURE `touch`()\nBEGIN SELECT 1; END"),
            "CREATE PROCEDURE `touch`()\nBEGIN SELECT 1; END"
        );
    }
}
