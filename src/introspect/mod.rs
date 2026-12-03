//! Read a [`Schema`] from a live database.
//!
//! Introspection runs plain SQL against the catalog of each database (`sqlite_master` and the
//! `pragma_*` functions, MySQL's `information_schema`, PostgreSQL's `pg_catalog`) and turns the
//! rows into the [`crate::model`]. The SQL runs through the [`Database`] trait, so the core does
//! not depend on any database client: the `laravel` feature implements it for a Laravel Rust
//! connection, and the tests implement it with rows in the form each catalog returns.
//!
//! Every query selects its values as text, and the row parsers in [`sqlite`], [`mysql`] and
//! [`postgres`] are plain functions over [`Row`]s, so they are tested without a database.

pub mod mysql;
pub mod postgres;
pub mod sqlite;

use std::collections::BTreeMap;
use std::future::Future;

use crate::error::{Error, Result};
use crate::model::{ColumnType, DefaultValue, Driver, Schema};

/// One result row, as column name to text. Column names are lowercased, and SQL NULL is `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row(BTreeMap<String, Option<String>>);

impl Row {
    /// An empty row.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a row from `(column, value)` pairs, where `None` is NULL.
    #[must_use]
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Self {
        let mut row = Self::new();
        for (column, value) in pairs {
            row.insert(column, value.map(str::to_owned));
        }
        row
    }

    /// Set a column's value.
    pub fn insert(&mut self, column: &str, value: Option<String>) {
        self.0.insert(column.to_ascii_lowercase(), value);
    }

    /// The column's value, or `None` when it's NULL or missing.
    #[must_use]
    pub fn get(&self, column: &str) -> Option<&str> {
        self.0.get(&column.to_ascii_lowercase()).and_then(Option::as_deref)
    }

    /// The column's value, or an error when it's NULL or missing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingColumn`] when the value is NULL or the column is missing.
    pub fn text(&self, column: &str) -> Result<String> {
        self.get(column)
            .map(str::to_owned)
            .ok_or_else(|| Error::MissingColumn(column.to_owned()))
    }

    /// The column's value as a boolean: `1`, `t`, `true`, `yes` and `y` are true.
    #[must_use]
    pub fn flag(&self, column: &str) -> bool {
        self.get(column).is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "t" | "true" | "yes" | "y"
            )
        })
    }

    /// The column's non-empty value.
    #[must_use]
    pub fn non_empty(&self, column: &str) -> Option<String> {
        self.get(column).filter(|value| !value.is_empty()).map(str::to_owned)
    }
}

/// A database connection that introspection runs its queries on.
///
/// `select` runs one query with positional bindings (`?` on SQLite and MySQL, `$1` on
/// PostgreSQL) and returns every row with its values as text.
pub trait Database: Send {
    /// The database the connection talks to.
    fn driver(&self) -> Driver;

    /// Run a query and return its rows.
    fn select(&mut self, sql: &str, bindings: &[String]) -> impl Future<Output = Result<Vec<Row>>> + Send;
}

/// Which tables, views and procedures to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntrospectOptions {
    /// Read only these tables and views. `None` reads all of them.
    pub tables: Option<Vec<String>>,
    /// Never read these tables and views.
    pub ignore: Vec<String>,
    /// Read views.
    pub views: bool,
    /// Read stored procedures (MySQL, MariaDB and PostgreSQL).
    pub procedures: bool,
    /// The table that records migrations, which is always left out.
    pub migrations_table: String,
}

impl Default for IntrospectOptions {
    fn default() -> Self {
        Self {
            tables: None,
            ignore: Vec::new(),
            views: true,
            procedures: true,
            migrations_table: "migrations".to_owned(),
        }
    }
}

impl IntrospectOptions {
    /// Whether a table or view named `name` is selected.
    #[must_use]
    pub fn selects(&self, name: &str) -> bool {
        if name == self.migrations_table || self.ignore.iter().any(|ignored| ignored == name) {
            return false;
        }
        self.tables
            .as_ref()
            .is_none_or(|tables| tables.iter().any(|table| table == name))
    }
}

/// Read the schema of `db`.
///
/// # Errors
///
/// Returns the first query error, or an error when a row can't be read.
pub async fn introspect<D: Database>(db: &mut D, options: &IntrospectOptions) -> Result<Schema> {
    match db.driver() {
        Driver::Sqlite => sqlite::introspect(db, options).await,
        Driver::MySql | Driver::MariaDb => mysql::introspect(db, options).await,
        Driver::Postgres => postgres::introspect(db, options).await,
    }
}

/// Parse a number literal into an integer or decimal default.
fn number(text: &str) -> Option<DefaultValue> {
    let text = text.trim();
    if let Ok(value) = text.parse::<i128>() {
        return Some(DefaultValue::Integer(value));
    }
    let digits = text.strip_prefix('-').unwrap_or(text);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next();
    let is_decimal = !whole.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.is_some_and(|fraction| !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit()));
    is_decimal.then(|| DefaultValue::Float(text.to_owned()))
}

/// Whether `text` names the current date or time, as each database writes it.
fn is_current_time(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    let lower = lower.trim_start_matches('(').trim_end_matches(')');
    let name = lower.split('(').next().unwrap_or_default().trim();
    matches!(
        name,
        "current_timestamp"
            | "now"
            | "current_date"
            | "current_time"
            | "localtimestamp"
            | "localtime"
            | "curdate"
            | "curtime"
    )
}

/// Fit a parsed default to the column's type: `0` and `1` become booleans on boolean columns,
/// numbers in quotes become numbers on numeric columns, and a current-time default on a column
/// that isn't temporal stays an expression.
fn fit_default(kind: &ColumnType, value: DefaultValue) -> DefaultValue {
    match (kind, value) {
        (ColumnType::Boolean, DefaultValue::Integer(value)) => DefaultValue::Boolean(value != 0),
        (ColumnType::Boolean, DefaultValue::Text(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "f" | "b'0'" => DefaultValue::Boolean(false),
            "1" | "true" | "t" | "b'1'" => DefaultValue::Boolean(true),
            _ => DefaultValue::Text(text),
        },
        (
            ColumnType::Integer(_)
            | ColumnType::Decimal { .. }
            | ColumnType::Float(_)
            | ColumnType::Double
            | ColumnType::Year,
            DefaultValue::Text(text),
        ) => number(&text).unwrap_or(DefaultValue::Text(text)),
        (kind, DefaultValue::CurrentTimestamp) if !kind.is_temporal() => {
            DefaultValue::Expression("CURRENT_TIMESTAMP".to_owned())
        }
        (_, value) => value,
    }
}

/// Strip the parentheses around a whole expression, such as `(lower('a'))`.
fn strip_outer_parens(text: &str) -> &str {
    let mut text = text.trim();
    while text.starts_with('(') && text.ends_with(')') {
        let inner = &text[1..text.len() - 1];
        // `(a) + (b)` starts and ends with parentheses that don't belong together.
        let mut depth = 0i32;
        let mut balanced = true;
        for ch in inner.chars() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth < 0 {
                        balanced = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !balanced || depth != 0 {
            break;
        }
        text = inner.trim();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_read_text_flags_and_nulls() {
        let row = Row::from_pairs([("Name", Some("id")), ("nullable", Some("t")), ("comment", None)]);
        assert_eq!(row.get("name"), Some("id"));
        assert!(row.flag("NULLABLE"));
        assert_eq!(row.get("comment"), None);
        assert!(matches!(row.text("comment"), Err(Error::MissingColumn(_))));
    }

    #[test]
    fn options_select_tables() {
        let mut options = IntrospectOptions::default();
        assert!(options.selects("users"));
        assert!(!options.selects("migrations"));
        options.ignore = vec!["logs".into()];
        options.tables = Some(vec!["users".into(), "logs".into()]);
        assert!(options.selects("users"));
        assert!(!options.selects("logs"));
        assert!(!options.selects("posts"));
    }

    #[test]
    fn numbers_and_parentheses() {
        assert_eq!(number("-12"), Some(DefaultValue::Integer(-12)));
        assert_eq!(number("8.50"), Some(DefaultValue::Float("8.50".into())));
        assert_eq!(number("1e5"), None);
        assert_eq!(strip_outer_parens("((lower('a')))"), "lower('a')");
        assert_eq!(strip_outer_parens("(a) + (b)"), "(a) + (b)");
        assert!(is_current_time("CURRENT_TIMESTAMP(3)"));
        assert!(is_current_time("now()"));
        assert!(!is_current_time("lower('x')"));
    }
}
