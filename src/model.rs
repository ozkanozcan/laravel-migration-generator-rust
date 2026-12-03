//! The database schema as the generator sees it: tables, columns with their schema builder types,
//! indexes, foreign keys, views and stored procedures.
//!
//! [`crate::introspect`] fills the model from a live database, and you may also build it by hand,
//! as the tests and the `plain` example do.

use std::fmt;

/// The database a schema was read from. Quoting, type names and defaults differ between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Driver {
    /// SQLite.
    Sqlite,
    /// MySQL.
    MySql,
    /// MariaDB.
    MariaDb,
    /// PostgreSQL.
    Postgres,
}

impl Driver {
    /// Whether the database is MySQL or MariaDB.
    #[must_use]
    pub const fn is_mysql(self) -> bool {
        matches!(self, Self::MySql | Self::MariaDb)
    }

    /// Whether integer columns may be unsigned, which only MySQL and MariaDB support.
    #[must_use]
    pub const fn supports_unsigned(self) -> bool {
        self.is_mysql()
    }

    /// Quote an identifier for this database's SQL.
    #[must_use]
    pub fn quote(self, name: &str) -> String {
        if self.is_mysql() {
            format!("`{}`", name.replace('`', "``"))
        } else {
            format!("\"{}\"", name.replace('"', "\"\""))
        }
    }

    /// Quote a possibly schema-qualified name such as `analytics.events`.
    #[must_use]
    pub fn quote_qualified(self, name: &str) -> String {
        name.split('.')
            .map(|part| self.quote(part))
            .collect::<Vec<_>>()
            .join(".")
    }
}

impl fmt::Display for Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Sqlite => "sqlite",
            Self::MySql => "mysql",
            Self::MariaDb => "mariadb",
            Self::Postgres => "pgsql",
        })
    }
}

/// Everything read from one database connection.
#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    /// The database the schema came from.
    pub driver: Driver,
    /// The database name, used to name a squashed migration.
    pub database: Option<String>,
    /// The tables, in name order.
    pub tables: Vec<Table>,
    /// The views, in name order.
    pub views: Vec<View>,
    /// The stored procedures, in name order.
    pub procedures: Vec<Procedure>,
}

impl Schema {
    /// An empty schema for `driver`.
    #[must_use]
    pub const fn new(driver: Driver) -> Self {
        Self {
            driver,
            database: None,
            tables: Vec::new(),
            views: Vec::new(),
            procedures: Vec::new(),
        }
    }

    /// Return the table named `name`.
    #[must_use]
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.iter().find(|table| table.name == name)
    }
}

/// A table with its columns, indexes and foreign keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// The table name, qualified with its schema when it isn't in the default one.
    pub name: String,
    /// The columns, in table order.
    pub columns: Vec<Column>,
    /// The indexes and the primary key.
    pub indexes: Vec<Index>,
    /// The foreign keys, in declaration order where the database reports it.
    pub foreign_keys: Vec<ForeignKey>,
    /// The table comment.
    pub comment: Option<String>,
    /// The MySQL or MariaDB default collation of the table.
    pub collation: Option<String>,
    /// Statements the schema builder can't express, such as a PostgreSQL expression index, run as
    /// raw SQL after the table is created.
    pub raw_statements: Vec<String>,
    /// Things the generator couldn't carry over, for the report.
    pub notes: Vec<String>,
}

impl Table {
    /// A table without columns.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Return the column named `name`.
    #[must_use]
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name == name)
    }

    /// The primary key, if the table has one.
    #[must_use]
    pub fn primary_key(&self) -> Option<&Index> {
        self.indexes.iter().find(|index| index.kind == IndexKind::Primary)
    }
}

/// A column and the schema builder method that recreates it.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    /// The column name.
    pub name: String,
    /// The schema builder type.
    pub kind: ColumnType,
    /// The type exactly as the database reports it, such as `varchar(255)`.
    pub db_type: String,
    /// Whether an integer column is unsigned (MySQL and MariaDB).
    pub unsigned: bool,
    /// Whether the column allows NULL.
    pub nullable: bool,
    /// The parsed default.
    pub default: Option<DefaultValue>,
    /// The default as the database reports it, for raw SQL.
    pub raw_default: Option<String>,
    /// Whether the database generates the values from a sequence.
    pub auto_increment: bool,
    /// Whether a MySQL or MariaDB timestamp updates itself when the row changes.
    pub on_update_current: bool,
    /// The column comment.
    pub comment: Option<String>,
    /// The MySQL or MariaDB character set of a text column.
    pub charset: Option<String>,
    /// The collation of a text column.
    pub collation: Option<String>,
    /// The expression of a generated column.
    pub generated: Option<Generated>,
}

impl Column {
    /// A NOT NULL column of `kind` without a default.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: ColumnType) -> Self {
        Self {
            name: name.into(),
            kind,
            db_type: String::new(),
            unsigned: false,
            nullable: false,
            default: None,
            raw_default: None,
            auto_increment: false,
            on_update_current: false,
            comment: None,
            charset: None,
            collation: None,
            generated: None,
        }
    }

    /// Allow NULL.
    #[must_use]
    pub const fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// Make the column unsigned.
    #[must_use]
    pub const fn unsigned(mut self) -> Self {
        self.unsigned = true;
        self
    }

    /// Make the column auto-incrementing.
    #[must_use]
    pub const fn auto_increment(mut self) -> Self {
        self.auto_increment = true;
        self
    }

    /// Set the default.
    #[must_use]
    pub fn default(mut self, value: DefaultValue) -> Self {
        self.default = Some(value);
        self
    }

    /// Set the comment.
    #[must_use]
    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }
}

/// The expression that computes a generated column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Generated {
    /// Computed when the column is read.
    Virtual(String),
    /// Computed when the row is written, and stored.
    Stored(String),
}

/// The size of an integer column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegerSize {
    /// 8 bits on MySQL and MariaDB.
    Tiny,
    /// 16 bits.
    Small,
    /// 24 bits on MySQL and MariaDB.
    Medium,
    /// 32 bits.
    Integer,
    /// 64 bits.
    Big,
}

/// The size of a MySQL or MariaDB text column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    /// `tinytext`.
    Tiny,
    /// `text`.
    Text,
    /// `mediumtext`.
    Medium,
    /// `longtext`.
    Long,
}

/// A column type, one variant per Laravel Rust schema builder method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnType {
    /// `char` with a length.
    Char(u32),
    /// `string`, a `varchar` with a length.
    String(u32),
    /// `tiny_text`, `text`, `medium_text` or `long_text`.
    Text(TextSize),
    /// An integer of some size.
    Integer(IntegerSize),
    /// `float` with its mantissa bits.
    Float(u8),
    /// `double`.
    Double,
    /// `decimal(total, places)`.
    Decimal {
        /// Total digits.
        total: u8,
        /// Digits after the decimal point.
        places: u8,
    },
    /// `boolean`.
    Boolean,
    /// `enumeration` with its values.
    Enum(Vec<String>),
    /// MySQL `set` with its values.
    Set(Vec<String>),
    /// `json`.
    Json,
    /// `jsonb`.
    Jsonb,
    /// `date`.
    Date,
    /// `date_time`, with fractional second digits when the database reports them.
    DateTime(Option<u8>),
    /// `time` or `time_tz`.
    Time {
        /// Fractional second digits.
        precision: Option<u8>,
        /// With a time zone (PostgreSQL).
        time_zone: bool,
    },
    /// `timestamp`, with fractional second digits when the database reports them.
    Timestamp(Option<u8>),
    /// `year`.
    Year,
    /// `binary`, with an optional length and whether it's fixed.
    Binary {
        /// Maximum or exact bytes.
        length: Option<u32>,
        /// Exactly `length` bytes.
        fixed: bool,
    },
    /// `uuid`.
    Uuid,
    /// `geometry`.
    Geometry,
    /// `geography`.
    Geography,
    /// `vector` with its dimensions.
    Vector(u32),
    /// A type the schema builder has no method for. The column is added with raw SQL, and the
    /// report lists it.
    Raw(String),
}

impl ColumnType {
    /// Whether the type is an integer.
    #[must_use]
    pub const fn is_integer(&self) -> bool {
        matches!(self, Self::Integer(_))
    }

    /// Whether the type is a date or time type, which `use_current` applies to.
    #[must_use]
    pub const fn is_temporal(&self) -> bool {
        matches!(
            self,
            Self::Date | Self::DateTime(_) | Self::Time { .. } | Self::Timestamp(_)
        )
    }

    /// Whether the type holds text, which a collation applies to.
    #[must_use]
    pub const fn is_textual(&self) -> bool {
        matches!(
            self,
            Self::Char(_) | Self::String(_) | Self::Text(_) | Self::Enum(_) | Self::Set(_)
        )
    }
}

/// A column default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultValue {
    /// An integer literal.
    Integer(i128),
    /// A decimal literal, kept as written, such as `8.50`.
    Float(String),
    /// A boolean literal.
    Boolean(bool),
    /// A text literal.
    Text(String),
    /// The current date or time.
    CurrentTimestamp,
    /// A SQL expression, such as `lower('ABC')`.
    Expression(String),
}

/// What kind of index an [`Index`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexKind {
    /// The primary key.
    Primary,
    /// A unique index.
    Unique,
    /// A plain index.
    Index,
    /// A full-text index.
    FullText,
    /// A spatial index.
    Spatial,
}

impl IndexKind {
    /// The last word of the framework's conventional index name.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Unique => "unique",
            Self::Index => "index",
            Self::FullText => "fulltext",
            Self::Spatial => "spatialindex",
        }
    }
}

/// An index or the primary key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    /// The index name. Empty when the database gives the index no meaningful name, such as a
    /// SQLite `integer primary key` or an index of an inline `unique` constraint.
    pub name: String,
    /// The indexed columns, in order.
    pub columns: Vec<String>,
    /// The kind of index.
    pub kind: IndexKind,
    /// The index method when it isn't the default, such as `gin` or `hash`.
    pub algorithm: Option<String>,
}

impl Index {
    /// An index without an algorithm.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: IndexKind, columns: &[&str]) -> Self {
        Self {
            name: name.into(),
            columns: columns.iter().map(|column| (*column).to_owned()).collect(),
            kind,
            algorithm: None,
        }
    }
}

/// What a foreign key does when the referenced row is deleted or its key changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferentialAction {
    /// Delete or update the row too.
    Cascade,
    /// Refuse the change.
    Restrict,
    /// Set the key to NULL.
    SetNull,
    /// Set the key to its default.
    SetDefault,
    /// Refuse the change at the end of the statement. The default of every database.
    NoAction,
}

impl ReferentialAction {
    /// Parse the action as a database reports it: a name such as `SET NULL`, or one of
    /// PostgreSQL's single-letter codes.
    #[must_use]
    pub fn parse(action: &str) -> Option<Self> {
        Some(match action.trim().to_ascii_lowercase().as_str() {
            "cascade" | "c" => Self::Cascade,
            "restrict" | "r" => Self::Restrict,
            "set null" | "n" => Self::SetNull,
            "set default" | "d" => Self::SetDefault,
            "no action" | "a" | "" => Self::NoAction,
            _ => return None,
        })
    }
}

/// A foreign key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignKey {
    /// The constraint name. SQLite doesn't report one.
    pub name: Option<String>,
    /// The referencing columns, in order.
    pub columns: Vec<String>,
    /// The referenced table.
    pub foreign_table: String,
    /// The referenced columns, in the same order.
    pub foreign_columns: Vec<String>,
    /// The action when the referenced key changes.
    pub on_update: ReferentialAction,
    /// The action when the referenced row is deleted.
    pub on_delete: ReferentialAction,
}

impl ForeignKey {
    /// A foreign key with `no action` on update and delete.
    #[must_use]
    pub fn new(columns: &[&str], foreign_table: impl Into<String>, foreign_columns: &[&str]) -> Self {
        Self {
            name: None,
            columns: columns.iter().map(|column| (*column).to_owned()).collect(),
            foreign_table: foreign_table.into(),
            foreign_columns: foreign_columns.iter().map(|column| (*column).to_owned()).collect(),
            on_update: ReferentialAction::NoAction,
            on_delete: ReferentialAction::NoAction,
        }
    }
}

/// A view and the statement that creates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// The view name.
    pub name: String,
    /// The complete `CREATE VIEW` statement.
    pub definition: String,
}

/// A stored procedure and the statement that creates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Procedure {
    /// The procedure name.
    pub name: String,
    /// The complete `CREATE PROCEDURE` statement.
    pub definition: String,
}

/// The framework's conventional name for an index or a foreign key: `{table}_{columns}_{suffix}`,
/// lowercased, with `-` and `.` replaced by `_`.
#[must_use]
pub fn conventional_name(table: &str, columns: &[String], suffix: &str) -> String {
    format!("{table}_{}_{suffix}", columns.join("_"))
        .to_lowercase()
        .replace(['-', '.'], "_")
}
