//! The generator's settings, which mirror the options of `migrate:generate`.

use jiff::civil::DateTime;

use crate::error::{Error, Result};

/// The default filename pattern of table migrations.
pub const TABLE_PATTERN: &str = "[datetime]_create_[name]_table.rs";
/// The default filename pattern of view migrations.
pub const VIEW_PATTERN: &str = "[datetime]_create_[name]_view.rs";
/// The default filename pattern of stored procedure migrations.
pub const PROCEDURE_PATTERN: &str = "[datetime]_create_[name]_proc.rs";
/// The default filename pattern of foreign key migrations.
pub const FOREIGN_KEY_PATTERN: &str = "[datetime]_add_foreign_keys_to_[name]_table.rs";

/// The format of `[datetime]` in filenames, the same as `make:migration`.
pub const DATETIME_FORMAT: &str = "%Y_%m_%d_%H%M%S";

/// The migration template. `{{ use }}` becomes the `use` lines and `{{ up }}` the body of
/// `migrate`, which receives the transaction as `tx`.
pub const DEFAULT_TEMPLATE: &str = "{{ use }}

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
{{ up }}
}
";

/// Filename patterns, where `[datetime]` is the migration's time and `[name]` the table, view or
/// procedure name with every character other than letters, digits and `_` replaced by `_`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilenamePatterns {
    /// Table migrations, default [`TABLE_PATTERN`].
    pub table: String,
    /// View migrations, default [`VIEW_PATTERN`].
    pub view: String,
    /// Stored procedure migrations, default [`PROCEDURE_PATTERN`].
    pub procedure: String,
    /// Foreign key migrations, default [`FOREIGN_KEY_PATTERN`].
    pub foreign_key: String,
}

impl Default for FilenamePatterns {
    fn default() -> Self {
        Self {
            table: TABLE_PATTERN.to_owned(),
            view: VIEW_PATTERN.to_owned(),
            procedure: PROCEDURE_PATTERN.to_owned(),
            foreign_key: FOREIGN_KEY_PATTERN.to_owned(),
        }
    }
}

impl FilenamePatterns {
    /// Check that every pattern ends in `.rs` and names a file in the migrations directory.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidPattern`] for the first pattern that doesn't.
    pub fn validate(&self) -> Result<()> {
        for pattern in [&self.table, &self.view, &self.procedure, &self.foreign_key] {
            if !pattern.ends_with(".rs") || pattern.contains(['/', '\\']) || !pattern.contains("[name]") {
                return Err(Error::InvalidPattern(pattern.clone()));
            }
        }
        Ok(())
    }
}

/// How the generator writes migrations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratorOptions {
    /// The time of the table migrations. Views, procedures and foreign keys each follow one second
    /// later, so they run after the tables.
    pub date: DateTime,
    /// The filename patterns.
    pub patterns: FilenamePatterns,
    /// Don't keep the database's index names (`--default-index-names`).
    pub default_index_names: bool,
    /// Don't keep the database's foreign key names (`--default-fk-names`).
    pub default_fk_names: bool,
    /// Keep the database's charsets and collations (`--use-db-collation`).
    pub use_db_collation: bool,
    /// Don't write view migrations (`--skip-views`).
    pub skip_views: bool,
    /// Don't write stored procedure migrations (`--skip-proc`).
    pub skip_procedures: bool,
    /// Don't write foreign key migrations (`--skip-foreign-keys`).
    pub skip_foreign_keys: bool,
    /// Write everything into one migration (`--squash`).
    pub squash: bool,
    /// Create each table only when it doesn't exist (`--with-has-table`).
    pub with_has_table: bool,
    /// The migration template, [`DEFAULT_TEMPLATE`] unless set.
    pub template: Option<String>,
}

impl GeneratorOptions {
    /// Options with the default patterns and every switch off, dated `date`.
    #[must_use]
    pub fn new(date: DateTime) -> Self {
        Self {
            date,
            patterns: FilenamePatterns::default(),
            default_index_names: false,
            default_fk_names: false,
            use_db_collation: false,
            skip_views: false,
            skip_procedures: false,
            skip_foreign_keys: false,
            squash: false,
            with_has_table: false,
            template: None,
        }
    }

    /// Options dated now, in UTC.
    #[must_use]
    pub fn now() -> Self {
        Self::new(now_utc())
    }
}

/// The current time in UTC, without fractional seconds.
#[must_use]
pub fn now_utc() -> DateTime {
    let now = jiff::tz::TimeZone::UTC.to_datetime(jiff::Timestamp::now());
    now.with().subsec_nanosecond(0).build().unwrap_or(now)
}

/// Parse the `--date` option: `2026-12-02 10:30:00`, `2026-12-02T10:30:00`, `2026-12-02`, or an
/// instant with an offset such as `2026-12-02T10:30:00Z`, which is converted to UTC.
///
/// # Errors
///
/// Returns [`Error::InvalidDate`] when the text is none of these.
pub fn parse_date(text: &str) -> Result<DateTime> {
    let trimmed = text.trim();
    let invalid = || Error::InvalidDate(text.to_owned());
    if let Ok(timestamp) = trimmed.parse::<jiff::Timestamp>() {
        return Ok(jiff::tz::TimeZone::UTC.to_datetime(timestamp));
    }
    if let Ok(datetime) = trimmed.replacen(' ', "T", 1).parse::<DateTime>() {
        return datetime.with().subsec_nanosecond(0).build().map_err(|_| invalid());
    }
    if let Ok(date) = trimmed.parse::<jiff::civil::Date>() {
        return Ok(date.to_datetime(jiff::civil::Time::midnight()));
    }
    Err(invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dates() {
        let expected = jiff::civil::date(2026, 12, 2).at(10, 30, 0, 0);
        assert_eq!(parse_date("2026-12-02 10:30:00").unwrap(), expected);
        assert_eq!(parse_date("2026-12-02T10:30:00").unwrap(), expected);
        assert_eq!(parse_date("2026-12-02T12:30:00+02:00").unwrap(), expected);
        assert_eq!(
            parse_date("2026-12-02").unwrap(),
            jiff::civil::date(2026, 12, 2).at(0, 0, 0, 0)
        );
        assert!(matches!(parse_date("next tuesday"), Err(Error::InvalidDate(_))));
    }

    #[test]
    fn validates_patterns() {
        assert!(FilenamePatterns::default().validate().is_ok());
        let mut patterns = FilenamePatterns {
            view: "[datetime]_create_[name]_view.php".into(),
            ..FilenamePatterns::default()
        };
        assert!(matches!(patterns.validate(), Err(Error::InvalidPattern(_))));
        patterns.view = "../[name].rs".into();
        assert!(patterns.validate().is_err());
    }
}
