use std::future::Future;

use ::laravel::db::AssertSqlSafe;
use ::laravel::db::{Connection, Driver as LaravelDriver};

use crate::error::{Error, Result};
use crate::generator::{Generation, Generator};
use crate::introspect::{self, Database, IntrospectOptions, Row};
use crate::model::{Driver, Schema};
use crate::options::GeneratorOptions;

/// Runs introspection queries on a Laravel Rust connection.
///
/// ```ignore
/// let mut database = ConnectionDatabase::new(laravel::db::default_connection()?);
/// let schema = introspect(&mut database, &IntrospectOptions::default()).await?;
/// ```
#[derive(Clone, Debug)]
pub struct ConnectionDatabase {
    connection: Connection,
}

impl ConnectionDatabase {
    /// Introspect `connection`.
    #[must_use]
    pub const fn new(connection: Connection) -> Self {
        Self { connection }
    }

    /// The connection.
    #[must_use]
    pub const fn connection(&self) -> &Connection {
        &self.connection
    }
}

impl Database for ConnectionDatabase {
    fn driver(&self) -> Driver {
        match self.connection.driver() {
            LaravelDriver::Sqlite => Driver::Sqlite,
            LaravelDriver::MySql => Driver::MySql,
            LaravelDriver::MariaDb => Driver::MariaDb,
            LaravelDriver::Postgres => Driver::Postgres,
        }
    }

    fn select(&mut self, sql: &str, bindings: &[String]) -> impl Future<Output = Result<Vec<Row>>> + Send {
        let mut query = self.connection.query(AssertSqlSafe(sql.to_owned()));
        for binding in bindings {
            query = query.bind(binding.clone());
        }
        async move {
            let rows = query.select().await.map_err(|error| Error::Query(error.to_string()))?;
            Ok(rows
                .iter()
                .map(|row| {
                    let mut out = Row::new();
                    for name in row.column_names() {
                        // Introspection selects text; a value that doesn't decode as text is
                        // treated as NULL, and a needed column then reports itself missing.
                        let value = row.try_get::<Option<String>>(name).ok().flatten();
                        out.insert(name, value);
                    }
                    out
                })
                .collect())
        }
    }
}

/// Read the schema of a Laravel Rust connection.
///
/// # Errors
///
/// Returns the first query error.
pub async fn introspect_connection(connection: &Connection, options: &IntrospectOptions) -> Result<Schema> {
    introspect::introspect(&mut ConnectionDatabase::new(connection.clone()), options).await
}

/// Read the schema of a connection and generate its migrations, without writing them.
///
/// # Errors
///
/// Returns the first query error, or an error when the options are invalid.
pub async fn generate(
    connection: &Connection,
    introspect: &IntrospectOptions,
    options: GeneratorOptions,
) -> Result<Generation> {
    let schema = introspect_connection(connection, introspect).await?;
    Generator::new(options).generate(&schema)
}
