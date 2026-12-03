use std::path::PathBuf;

use ::laravel::config::Section;
use ::laravel::console::{Console, command};
use ::laravel::db::{self, AnyConnection};

use crate::generator::{Generator, MigrationFile};
use crate::integration::config::MigrationGeneratorConfig;
use crate::integration::database::introspect_connection;
use crate::introspect::IntrospectOptions;
use crate::options::{GeneratorOptions, now_utc, parse_date};
use crate::writer::write_files;

/// Generate migrations from an existing database.
#[command("migrate:generate")]
#[allow(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "one parameter per option"
)]
pub async fn migrate_generate(
    /// Tables or views to generate migrations for, separated by commas: users,posts,comments.
    #[arg(value_name = "TABLES")]
    table_list: Option<String>,
    /// The database connection to use.
    #[arg(short = 'c', long)]
    connection: Option<String>,
    /// Tables or views to generate migrations for, separated by commas: users,posts,comments.
    #[arg(short = 't', long = "tables", value_name = "TABLES")]
    tables: Option<String>,
    /// Tables or views to leave out, separated by commas: users,posts,comments.
    #[arg(short = 'i', long)]
    ignore: Option<String>,
    /// Where the migrations are written, relative to the base path.
    #[arg(short = 'p', long)]
    path: Option<String>,
    /// A migration template with `{{ use }}` and `{{ up }}` placeholders.
    #[arg(long = "template-path")]
    template_path: Option<String>,
    /// The date of the migrations, such as `2026-12-02 10:30:00`. Views, procedures and foreign keys follow one second
    /// apart.
    #[arg(long)]
    date: Option<String>,
    /// Table migration filename pattern, default: [datetime]_create_[name]_table.rs
    #[arg(long = "table-filename")]
    table_filename: Option<String>,
    /// View migration filename pattern, default: [datetime]_create_[name]_view.rs
    #[arg(long = "view-filename")]
    view_filename: Option<String>,
    /// Stored procedure migration filename pattern, default: [datetime]_create_[name]_proc.rs
    #[arg(long = "proc-filename")]
    proc_filename: Option<String>,
    /// Foreign key migration filename pattern, default: [datetime]_add_foreign_keys_to_[name]_table.rs
    #[arg(long = "fk-filename")]
    fk_filename: Option<String>,
    /// Record the migrations in the `migrations` table with this batch number. 0 makes them the first batch.
    #[arg(long = "log-with-batch", value_name = "BATCH")]
    log_with_batch: Option<i64>,
    /// Don't keep the database's index names.
    #[arg(long = "default-index-names")]
    default_index_names: bool,
    /// Don't keep the database's foreign key names.
    #[arg(long = "default-fk-names")]
    default_fk_names: bool,
    /// Keep the database's charsets and collations.
    #[arg(long = "use-db-collation")]
    use_db_collation: bool,
    /// Don't record the migrations in the `migrations` table.
    #[arg(long = "skip-log")]
    skip_log: bool,
    /// Don't generate views.
    #[arg(long = "skip-views")]
    skip_views: bool,
    /// Don't generate stored procedures.
    #[arg(long = "skip-proc")]
    skip_proc: bool,
    /// Don't generate foreign keys.
    #[arg(long = "skip-foreign-keys")]
    skip_foreign_keys: bool,
    /// Generate everything into one migration.
    #[arg(long)]
    squash: bool,
    /// Create each table only when it doesn't exist, with `has_table`.
    #[arg(long = "with-has-table")]
    with_has_table: bool,
    console: &mut Console,
    config: Section<MigrationGeneratorConfig>,
) -> laravel::Result<()> {
    let connection = match &connection {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    };
    let base_path = ::laravel::config().app.base_path.clone();

    let list = |value: Option<&String>| -> Option<Vec<String>> {
        value.map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
    };
    let introspect = IntrospectOptions {
        tables: list(table_list.as_ref().or(tables.as_ref())),
        ignore: list(ignore.as_ref()).unwrap_or_default(),
        views: !skip_views,
        procedures: !skip_proc,
        ..IntrospectOptions::default()
    };

    let mut options = GeneratorOptions::new(match &date {
        Some(date) => parse_date(date)?,
        None => now_utc(),
    });
    options.patterns = config.patterns();
    if let Some(pattern) = table_filename {
        options.patterns.table = pattern;
    }
    if let Some(pattern) = view_filename {
        options.patterns.view = pattern;
    }
    if let Some(pattern) = proc_filename {
        options.patterns.procedure = pattern;
    }
    if let Some(pattern) = fk_filename {
        options.patterns.foreign_key = pattern;
    }
    options.default_index_names = default_index_names;
    options.default_fk_names = default_fk_names;
    options.use_db_collation = use_db_collation;
    options.skip_views = skip_views;
    options.skip_procedures = skip_proc;
    options.skip_foreign_keys = skip_foreign_keys;
    options.squash = squash;
    options.with_has_table = with_has_table;
    if let Some(template) = template_path.or_else(|| config.template_path.clone()) {
        let template = absolute(&base_path, &template);
        options.template = Some(std::fs::read_to_string(&template).map_err(|source| crate::Error::Io {
            path: template.clone(),
            source,
        })?);
    }
    options.patterns.validate()?;

    console.info(format!("Using connection: {}", connection.name()));
    let schema = introspect_connection(&connection, &introspect).await?;
    let mut names: Vec<&str> = schema.tables.iter().map(|table| table.name.as_str()).collect();
    names.extend(schema.views.iter().map(|view| view.name.as_str()));
    console.info(format!("Generating migrations for: {}", names.join(",")));

    let batch = log_batch(console, &connection, log_with_batch, skip_log).await?;

    let generation = Generator::new(options).generate(&schema)?;
    let directory = absolute(&base_path, path.as_deref().unwrap_or(&config.path));
    let written = write_files(&directory, &generation.files)?;
    for path in &written {
        let shown = path.strip_prefix(&base_path).unwrap_or(path);
        console.line(format!("Created: {}", shown.display()));
    }
    for note in &generation.notes {
        console.warn(format!("{}: {}", note.object, note.message));
    }
    if let Some(batch) = batch {
        record(&connection, &generation.files, batch).await?;
        console.info(format!(
            "Recorded {} migrations in batch {batch}.",
            generation.files.len()
        ));
    }

    console.success(format!("Generated {} migrations.", generation.files.len()));
    Ok(())
}

/// The batch to record the migrations in, if any: `--log-with-batch`, or the answers to two
/// questions when the command runs interactively.
async fn log_batch(
    console: &mut Console,
    connection: &AnyConnection,
    log_with_batch: Option<i64>,
    skip_log: bool,
) -> laravel::Result<Option<i64>> {
    if skip_log {
        return Ok(None);
    }
    if log_with_batch.is_some() {
        return Ok(log_with_batch);
    }
    if !console.is_interactive() {
        return Ok(None);
    }
    if !console
        .confirm("Do you want to log these migrations in the migrations table?")
        .default(true)
        .await?
    {
        return Ok(None);
    }
    let next = next_batch(connection).await?;
    let answer = console
        .ask(format!(
            "Next Batch Number is: {next}. We recommend using Batch Number 0 so that it becomes the \"first\" migration."
        ))
        .default("0")
        .await?;
    Ok(Some(answer.trim().parse().unwrap_or(0)))
}

async fn next_batch(connection: &AnyConnection) -> laravel::Result<i64> {
    if !connection.schema().has_table("migrations").await? {
        return Ok(1);
    }
    let rows = connection
        .query("select max(batch) as batch from migrations")
        .select()
        .await?;
    let current: Option<i64> = match rows.first() {
        Some(row) => row.try_get("batch")?,
        None => None,
    };
    Ok(current.unwrap_or(0) + 1)
}

/// Record the migrations as run, creating the `migrations` table as `migrate` does.
async fn record(connection: &AnyConnection, files: &[MigrationFile], batch: i64) -> laravel::Result<()> {
    if !connection.schema().has_table("migrations").await? {
        connection
            .schema()
            .create("migrations", |table| {
                table.increments("id");
                table.string("migration");
                table.integer("batch");
            })
            .await?;
    }
    for file in files {
        let name = file.name();
        db::query!(
            connection,
            "INSERT INTO migrations (migration, batch) VALUES ({name}, {batch})"
        )
        .insert()
        .await?;
    }
    Ok(())
}

fn absolute(base: &std::path::Path, path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    if path.is_absolute() { path } else { base.join(path) }
}
