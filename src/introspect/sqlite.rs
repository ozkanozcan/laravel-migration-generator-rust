//! SQLite introspection, from `sqlite_master` and the `pragma_table_xinfo`,
//! `pragma_index_list`, `pragma_index_info` and `pragma_foreign_key_list` functions.
//!
//! SQLite keeps no catalog of check constraints, generated expressions, collations or
//! `autoincrement`, so these come from the table's `create table` statement, which
//! [`column_definitions`] splits into one definition per column.

use std::collections::BTreeMap;

use super::{Database, IntrospectOptions, Row, fit_default, is_current_time, number, strip_outer_parens};
use crate::error::Result;
use crate::model::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generated, Index, IndexKind, ReferentialAction, Schema,
    Table, View,
};
use crate::types::{TypeName, literal_list, map_type, split_top_level, unquote_literal};

/// The tables of the `main` database, with their `create table` statements.
pub const TABLES: &str = "select name, sql from sqlite_master where type = 'table' \
     and name not like 'sqlite\\_%' escape '\\' order by name";

/// A table's columns, including generated ones. Binds the table name.
pub const COLUMNS: &str = "select name, type, cast(\"notnull\" as text) as \"notnull\", dflt_value, \
     cast(pk as text) as pk, cast(hidden as text) as hidden from pragma_table_xinfo(?) order by cid";

/// A table's indexes with their columns and `create index` statements. Binds the table name.
pub const INDEXES: &str = "select l.name as name, cast(l.\"unique\" as text) as is_unique, l.origin as origin, \
     cast(l.partial as text) as partial, \
     (select group_concat(coalesce(i.name, ''), ',') from (select name from pragma_index_info(l.name) order by seqno) i) \
     as columns, (select m.sql from sqlite_master m where m.type = 'index' and m.name = l.name) as sql \
     from pragma_index_list(?) l order by l.name";

/// A table's foreign keys, one row per column, in declaration order. Binds the table name.
pub const FOREIGN_KEYS: &str = "select cast(id as text) as id, cast(seq as text) as seq, \"table\" as foreign_table, \
     \"from\" as column_name, \"to\" as foreign_column, on_update, on_delete \
     from pragma_foreign_key_list(?) order by id desc, seq";

/// The views, with their `create view` statements.
pub const VIEWS: &str = "select name, sql from sqlite_master where type = 'view' order by name";

pub(super) async fn introspect<D: Database>(db: &mut D, options: &IntrospectOptions) -> Result<Schema> {
    let mut schema = Schema::new(Driver::Sqlite);
    schema.database = Some("main".to_owned());

    let tables = db.select(TABLES, &[]).await?;
    let virtual_tables: Vec<String> = tables
        .iter()
        .filter(|row| row.get("sql").is_some_and(is_virtual))
        .filter_map(|row| row.get("name").map(str::to_owned))
        .collect();
    for row in &tables {
        let name = row.text("name")?;
        if !options.selects(&name) || is_shadow_table(&name, &virtual_tables) {
            continue;
        }
        let sql = row.get("sql").unwrap_or_default().to_owned();
        if is_virtual(&sql) {
            let mut table = Table::new(&name);
            table.raw_statements.push(sql);
            table.notes.push("virtual table, created with raw SQL".to_owned());
            schema.tables.push(table);
            continue;
        }
        let binding = [name.clone()];
        let columns = db.select(COLUMNS, &binding).await?;
        let indexes = db.select(INDEXES, &binding).await?;
        let foreign_keys = db.select(FOREIGN_KEYS, &binding).await?;
        schema
            .tables
            .push(table(&name, &sql, &columns, &indexes, &foreign_keys)?);
    }

    if options.views {
        for row in db.select(VIEWS, &[]).await? {
            let name = row.text("name")?;
            if options.selects(&name) {
                schema.views.push(View {
                    name,
                    definition: row.text("sql")?,
                });
            }
        }
    }

    Ok(schema)
}

fn is_virtual(sql: &str) -> bool {
    sql.trim_start()
        .get(..20)
        .is_some_and(|start| start.eq_ignore_ascii_case("create virtual table"))
}

/// The tables that an FTS or R-Tree virtual table creates for itself, such as `docs_content`.
fn is_shadow_table(name: &str, virtual_tables: &[String]) -> bool {
    virtual_tables.iter().any(|table| {
        name.len() > table.len() + 1 && name.starts_with(table.as_str()) && name[table.len()..].starts_with('_')
    })
}

/// Build a table from its `create table` statement and the rows of [`COLUMNS`], [`INDEXES`] and
/// [`FOREIGN_KEYS`].
///
/// # Errors
///
/// Returns an error when a row lacks a column that the queries select.
pub fn table(name: &str, sql: &str, columns: &[Row], indexes: &[Row], foreign_keys: &[Row]) -> Result<Table> {
    let definitions = column_definitions(sql);
    let mut table = Table::new(name);

    let mut primary: Vec<(u32, String)> = Vec::new();
    for row in columns {
        let column_name = row.text("name")?;
        let declared = row.get("type").unwrap_or_default().to_owned();
        let definition = definitions.columns.get(&column_name.to_ascii_lowercase());
        let pk: u32 = row.get("pk").and_then(|pk| pk.parse().ok()).unwrap_or(0);
        if pk > 0 {
            primary.push((pk, column_name.clone()));
        }

        let (mut kind, _) = map_type(Driver::Sqlite, &declared);
        if matches!(kind, ColumnType::String(_) | ColumnType::Char(_))
            && let Some(values) = definitions.enums.get(&column_name.to_ascii_lowercase())
        {
            kind = ColumnType::Enum(values.clone());
        }

        let mut column = Column::new(&column_name, kind);
        column.db_type = declared;
        column.nullable = !row.flag("notnull");
        column.raw_default = row.get("dflt_value").map(str::to_owned);
        column.default = column
            .raw_default
            .as_deref()
            .and_then(parse_default)
            .map(|value| fit_default(&column.kind, value));
        if let Some(definition) = definition {
            column.collation = definition.collation.clone();
            column.generated = match (row.get("hidden"), &definition.generated) {
                (Some("2"), Some(expression)) => Some(Generated::Virtual(expression.clone())),
                (Some("3"), Some(expression)) => Some(Generated::Stored(expression.clone())),
                _ => None,
            };
        }
        if column.generated.is_some() {
            column.nullable = false;
        }
        table.columns.push(column);
    }

    primary.sort();
    if let [(_, only)] = primary.as_slice() {
        let autoincrement = definitions
            .columns
            .get(&only.to_ascii_lowercase())
            .is_some_and(|definition| definition.autoincrement);
        if let Some(column) = table.columns.iter_mut().find(|column| &column.name == only)
            && autoincrement
            && column.kind.is_integer()
        {
            column.auto_increment = true;
        }
    }
    if !primary.is_empty() {
        table.indexes.push(Index {
            name: String::new(),
            columns: primary.into_iter().map(|(_, column)| column).collect(),
            kind: IndexKind::Primary,
            algorithm: None,
        });
    }

    for row in indexes {
        let index_name = row.text("name")?;
        let origin = row.get("origin").unwrap_or("c");
        if origin == "pk" {
            continue;
        }
        let columns: Vec<String> = row
            .get("columns")
            .unwrap_or_default()
            .split(',')
            .map(str::to_owned)
            .collect();
        let expression = columns.iter().any(String::is_empty);
        if expression || row.flag("partial") {
            match row.get("sql") {
                Some(sql) => {
                    table.raw_statements.push(sql.to_owned());
                    table.notes.push(format!(
                        "index `{index_name}` has expressions or a condition, created with raw SQL"
                    ));
                }
                None => table
                    .notes
                    .push(format!("index `{index_name}` has expressions and was skipped")),
            }
            continue;
        }
        let kind = if row.flag("is_unique") {
            IndexKind::Unique
        } else {
            IndexKind::Index
        };
        table.indexes.push(Index {
            // An inline `unique` constraint's index is named `sqlite_autoindex_*`.
            name: if origin == "u" { String::new() } else { index_name },
            columns,
            kind,
            algorithm: None,
        });
    }

    table.foreign_keys = foreign_keys_from(foreign_keys)?;
    Ok(table)
}

fn foreign_keys_from(rows: &[Row]) -> Result<Vec<ForeignKey>> {
    let mut keys: Vec<(String, ForeignKey)> = Vec::new();
    for row in rows {
        let id = row.text("id")?;
        let column = row.text("column_name")?;
        let foreign_column = row.get("foreign_column").unwrap_or("id").to_owned();
        if let Some((_, key)) = keys.iter_mut().find(|(key_id, _)| *key_id == id) {
            key.columns.push(column);
            key.foreign_columns.push(foreign_column);
            continue;
        }
        let mut key = ForeignKey::new(&[], row.text("foreign_table")?, &[]);
        key.columns.push(column);
        key.foreign_columns.push(foreign_column);
        key.on_update =
            ReferentialAction::parse(row.get("on_update").unwrap_or_default()).unwrap_or(ReferentialAction::NoAction);
        key.on_delete =
            ReferentialAction::parse(row.get("on_delete").unwrap_or_default()).unwrap_or(ReferentialAction::NoAction);
        keys.push((id, key));
    }
    Ok(keys.into_iter().map(|(_, key)| key).collect())
}

/// Parse a SQLite `dflt_value`, which is the default as written in `create table`.
#[must_use]
pub fn parse_default(text: &str) -> Option<DefaultValue> {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("null") {
        return None;
    }
    if let Some(value) = unquote_literal(trimmed) {
        return Some(DefaultValue::Text(value));
    }
    if let Some(value) = number(trimmed) {
        return Some(value);
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "true" => return Some(DefaultValue::Boolean(true)),
        "false" => return Some(DefaultValue::Boolean(false)),
        _ => {}
    }
    let expression = strip_outer_parens(trimmed);
    if is_current_time(expression) && !expression.contains(['\'', ',']) {
        return Some(DefaultValue::CurrentTimestamp);
    }
    if let Some(value) = unquote_literal(expression) {
        return Some(DefaultValue::Text(value));
    }
    Some(DefaultValue::Expression(expression.to_owned()))
}

/// What a column's definition in `create table` says beyond its type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnSql {
    /// The column is `autoincrement`.
    pub autoincrement: bool,
    /// The `collate` name.
    pub collation: Option<String>,
    /// The expression of `generated always as (..)`.
    pub generated: Option<String>,
}

/// The column definitions of a `create table` statement, by lowercased column name, and the
/// values of `check (column in (..))` constraints, by lowercased column name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Definitions {
    /// Each column's definition.
    pub columns: BTreeMap<String, ColumnSql>,
    /// Each column's allowed values.
    pub enums: BTreeMap<String, Vec<String>>,
}

/// Split a `create table` statement into its column definitions and check constraints.
#[must_use]
pub fn column_definitions(sql: &str) -> Definitions {
    let mut definitions = Definitions::default();
    let Some(open) = sql.find('(') else {
        return definitions;
    };
    let close = sql.rfind(')').unwrap_or(sql.len());
    if close <= open {
        return definitions;
    }
    for part in split_top_level(&sql[open + 1..close], ',') {
        let part = part.trim();
        let masked = mask_quotes(part).to_ascii_lowercase();
        let first_word = masked.split_whitespace().next().unwrap_or_default();
        if matches!(first_word, "constraint" | "primary" | "unique" | "check" | "foreign") {
            if let Some((column, values)) = check_in_list(part, &masked) {
                definitions.enums.insert(column.to_ascii_lowercase(), values);
            }
            continue;
        }
        let Some((name, rest_start)) = identifier(part) else {
            continue;
        };
        let rest = &part[rest_start..];
        let rest_masked = &masked[rest_start..];
        let key = name.to_ascii_lowercase();
        if let Some((column, values)) = check_in_list(rest, rest_masked)
            && column.eq_ignore_ascii_case(&name)
        {
            definitions.enums.insert(key.clone(), values);
        }
        definitions.columns.insert(
            key,
            ColumnSql {
                autoincrement: has_word(rest_masked, "autoincrement"),
                collation: word_after(rest, rest_masked, "collate"),
                generated: generated_expression(rest, rest_masked),
            },
        );
    }
    definitions
}

/// Replace the text inside quotes with spaces, keeping byte positions, so keyword searches skip
/// string literals and quoted names.
fn mask_quotes(text: &str) -> String {
    let mut masked = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        match quote {
            Some(q) if ch == q => {
                quote = None;
                masked.push(ch);
            }
            Some(_) => masked.extend(std::iter::repeat_n(' ', ch.len_utf8())),
            None => {
                if matches!(ch, '\'' | '"' | '`' | '[') {
                    quote = Some(if ch == '[' { ']' } else { ch });
                }
                masked.push(ch);
            }
        }
    }
    masked
}

/// Read a quoted or bare identifier at the start of `text`, and where the rest begins.
fn identifier(text: &str) -> Option<(String, usize)> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    let close = match first {
        '"' => '"',
        '`' => '`',
        '[' => ']',
        _ => {
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            return Some((text[..end].to_owned(), end));
        }
    };
    let mut name = String::new();
    let mut iter = text[1..].char_indices().peekable();
    while let Some((index, ch)) = iter.next() {
        if ch == close {
            if close != ']' && iter.peek().is_some_and(|(_, next)| *next == close) {
                name.push(ch);
                iter.next();
                continue;
            }
            return Some((name, index + 2));
        }
        name.push(ch);
    }
    None
}

/// Whether `word` appears as a whole word in the masked, lowercased text.
fn has_word(masked: &str, word: &str) -> bool {
    word_position(masked, word).is_some()
}

fn word_position(masked: &str, word: &str) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut from = 0;
    while let Some(found) = masked[from..].find(word) {
        let start = from + found;
        let end = start + word.len();
        let before = start == 0 || !is_word_byte(bytes[start - 1]);
        let after = end == bytes.len() || !is_word_byte(bytes[end]);
        if before && after {
            return Some(start);
        }
        from = end;
    }
    None
}

const fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The identifier after `keyword`, such as the collation name after `collate`.
fn word_after(original: &str, masked: &str, keyword: &str) -> Option<String> {
    let start = word_position(masked, keyword)? + keyword.len();
    let rest = original[start..].trim_start();
    identifier(rest).map(|(name, _)| name).filter(|name| !name.is_empty())
}

/// The expression of `generated always as (..)` or the shorter `as (..)`.
fn generated_expression(original: &str, masked: &str) -> Option<String> {
    let start = word_position(masked, "as")?;
    let after = start + 2;
    let open = after + masked[after..].find('(')?;
    if !masked[after..open].trim().is_empty() {
        return None;
    }
    let close = matching(masked, open)?;
    Some(original[open + 1..close].trim().to_owned())
}

/// The index of the parenthesis that closes the one at `open`, in masked text.
fn matching(masked: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in masked.bytes().enumerate().skip(open) {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The column and values of `check (column in ('a', 'b'))`.
fn check_in_list(original: &str, masked: &str) -> Option<(String, Vec<String>)> {
    let start = word_position(masked, "check")? + "check".len();
    let open = start + masked[start..].find('(')?;
    let close = matching(masked, open)?;
    let inner = original[open + 1..close].trim();
    let (column, rest) = identifier(inner)?;
    let rest = inner[rest..].trim_start();
    let rest_lower = rest.to_ascii_lowercase();
    let list = rest_lower.strip_prefix("in")?.trim_start();
    if !list.starts_with('(') {
        return None;
    }
    let list_start = rest.len() - list.len();
    let parsed = TypeName::parse(&format!("in{}", &rest[list_start..]));
    let values = literal_list(&parsed.args)?;
    (!values.is_empty()).then_some((column, values))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, Option<&str>)]) -> Row {
        Row::from_pairs(pairs.iter().copied())
    }

    const POSTS: &str = "CREATE TABLE \"posts\" (\"id\" integer primary key autoincrement not null, \
        \"status\" varchar check (\"status\" in ('draft', 'it''s')) not null default 'draft', \
        \"title\" varchar(100) collate nocase not null, \
        \"total\" numeric generated always as (price * 2) stored, \"price\" numeric not null default '9.50', \
        CONSTRAINT \"kind_check\" CHECK (kind IN ('a', 'b')), \"kind\" varchar)";

    #[test]
    fn splits_create_table() {
        let definitions = column_definitions(POSTS);
        assert!(definitions.columns["id"].autoincrement);
        assert!(!definitions.columns["status"].autoincrement);
        assert_eq!(definitions.enums["status"], ["draft", "it's"]);
        assert_eq!(definitions.enums["kind"], ["a", "b"]);
        assert_eq!(definitions.columns["title"].collation.as_deref(), Some("nocase"));
        assert_eq!(definitions.columns["total"].generated.as_deref(), Some("price * 2"));
        assert_eq!(definitions.columns["price"].generated, None);
    }

    #[test]
    fn parses_defaults() {
        assert_eq!(parse_default("'it''s'"), Some(DefaultValue::Text("it's".into())));
        assert_eq!(parse_default("0"), Some(DefaultValue::Integer(0)));
        assert_eq!(parse_default("CURRENT_TIMESTAMP"), Some(DefaultValue::CurrentTimestamp));
        assert_eq!(parse_default("NULL"), None);
        assert_eq!(
            parse_default("(lower('ABC'))"),
            Some(DefaultValue::Expression("lower('ABC')".into()))
        );
    }

    #[test]
    fn builds_a_table_from_rows() {
        let columns = [
            row(&[
                ("name", Some("id")),
                ("type", Some("integer")),
                ("notnull", Some("1")),
                ("dflt_value", None),
                ("pk", Some("1")),
                ("hidden", Some("0")),
            ]),
            row(&[
                ("name", Some("status")),
                ("type", Some("varchar")),
                ("notnull", Some("1")),
                ("dflt_value", Some("'draft'")),
                ("pk", Some("0")),
                ("hidden", Some("0")),
            ]),
            row(&[
                ("name", Some("total")),
                ("type", Some("numeric")),
                ("notnull", Some("0")),
                ("dflt_value", None),
                ("pk", Some("0")),
                ("hidden", Some("3")),
            ]),
            row(&[
                ("name", Some("price")),
                ("type", Some("numeric")),
                ("notnull", Some("1")),
                ("dflt_value", Some("'9.50'")),
                ("pk", Some("0")),
                ("hidden", Some("0")),
            ]),
        ];
        let indexes = [
            row(&[
                ("name", Some("sqlite_autoindex_posts_1")),
                ("is_unique", Some("1")),
                ("origin", Some("u")),
                ("partial", Some("0")),
                ("columns", Some("status")),
            ]),
            row(&[
                ("name", Some("posts_lower_title")),
                ("is_unique", Some("0")),
                ("origin", Some("c")),
                ("partial", Some("0")),
                ("columns", Some("")),
                ("sql", Some("CREATE INDEX posts_lower_title ON posts (lower(title))")),
            ]),
        ];
        let foreign_keys = [row(&[
            ("id", Some("0")),
            ("seq", Some("0")),
            ("foreign_table", Some("users")),
            ("column_name", Some("user_id")),
            ("foreign_column", Some("id")),
            ("on_update", Some("NO ACTION")),
            ("on_delete", Some("CASCADE")),
        ])];
        let table = table("posts", POSTS, &columns, &indexes, &foreign_keys).unwrap();

        let id = table.column("id").unwrap();
        assert!(id.auto_increment);
        let status = table.column("status").unwrap();
        assert_eq!(status.kind, ColumnType::Enum(vec!["draft".into(), "it's".into()]));
        assert_eq!(status.default, Some(DefaultValue::Text("draft".into())));
        let total = table.column("total").unwrap();
        assert_eq!(total.generated, Some(Generated::Stored("price * 2".into())));
        let price = table.column("price").unwrap();
        assert_eq!(price.default, Some(DefaultValue::Float("9.50".into())));

        assert_eq!(table.primary_key().unwrap().columns, ["id"]);
        assert!(
            table
                .indexes
                .iter()
                .any(|index| index.kind == IndexKind::Unique && index.name.is_empty())
        );
        assert_eq!(
            table.raw_statements,
            ["CREATE INDEX posts_lower_title ON posts (lower(title))"]
        );
        assert_eq!(table.foreign_keys[0].on_delete, ReferentialAction::Cascade);
    }
}
