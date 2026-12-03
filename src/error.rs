use std::path::PathBuf;

/// The errors of introspection, generation and writing.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A query against the database failed. The message comes from the database driver.
    #[error("introspection query failed: {0}")]
    Query(String),
    /// A row lacked a column that the introspection query selects.
    #[error("the introspection row has no `{0}` column")]
    MissingColumn(String),
    /// A value in an introspection row couldn't be read.
    #[error("unexpected value `{value}` in column `{column}`")]
    InvalidValue {
        /// The column.
        column: String,
        /// The value.
        value: String,
    },
    /// The `--date` option isn't a date the generator understands.
    #[error("`{0}` isn't a date; use a format such as `2026-12-02 10:30:00`, `2026-12-02` or `2026-12-02T10:30:00Z`")]
    InvalidDate(String),
    /// A filename pattern doesn't end in `.rs` or contains a path separator.
    #[error("the filename pattern `{0}` must end in `.rs` and must not contain `/` or `\\`")]
    InvalidPattern(String),
    /// The migration template has no `{{ up }}` placeholder.
    #[error("the migration template has no `{{{{ up }}}}` placeholder")]
    InvalidTemplate,
    /// Reading or writing a file failed.
    #[error("`{}`: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
}

/// A `Result` with this crate's [`Error`].
pub type Result<T, E = Error> = std::result::Result<T, E>;
