//! Turn a [`Schema`] into Laravel Rust migration files.
//!
//! Each table becomes a `create` migration that uses the schema builder, each view and stored
//! procedure a migration that runs its `CREATE` statement, and the foreign keys of each table an
//! `alter` migration that runs after every table exists. With `squash`, all of them go into one
//! file. A column whose type the schema builder can't express is added with raw SQL after the
//! table is created, and the [`Generation::notes`] list it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use jiff::ToSpan as _;
use jiff::civil::DateTime;

use crate::error::{Error, Result};
use crate::model::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generated, Index, IndexKind, IntegerSize, Procedure,
    ReferentialAction, Schema, Table, TextSize, View, conventional_name,
};
use crate::options::{DATETIME_FORMAT, DEFAULT_TEMPLATE, GeneratorOptions};

/// What a migration file creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrationKind {
    /// A table, with its indexes.
    Table,
    /// A view.
    View,
    /// A stored procedure.
    Procedure,
    /// The foreign keys of a table.
    ForeignKeys,
    /// Everything, in one file.
    Squashed,
}

/// One generated migration file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationFile {
    /// The filename, such as `2026_12_02_103000_create_users_table.rs`.
    pub filename: String,
    /// What the migration creates.
    pub kind: MigrationKind,
    /// The table, view or procedure it creates.
    pub object: String,
    /// The Rust source.
    pub contents: String,
}

impl MigrationFile {
    /// The migration's name, which the `migrations` table records: the filename without `.rs`.
    #[must_use]
    pub fn name(&self) -> &str {
        self.filename.strip_suffix(".rs").unwrap_or(&self.filename)
    }
}

/// Something the generator couldn't carry over exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The table, view or procedure.
    pub object: String,
    /// What happened.
    pub message: String,
}

/// The generated migrations and the notes about them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Generation {
    /// The migration files, in the order they run.
    pub files: Vec<MigrationFile>,
    /// What couldn't be carried over exactly, such as types without a schema builder method.
    pub notes: Vec<Note>,
}

/// Writes migrations for a schema.
#[derive(Clone, Debug)]
pub struct Generator {
    options: GeneratorOptions,
}

impl Generator {
    /// A generator with `options`.
    #[must_use]
    pub const fn new(options: GeneratorOptions) -> Self {
        Self { options }
    }

    /// The options.
    #[must_use]
    pub const fn options(&self) -> &GeneratorOptions {
        &self.options
    }

    /// Generate the migrations of every table, view and procedure in `schema`.
    ///
    /// # Errors
    ///
    /// Returns an error when a filename pattern or the template is invalid.
    pub fn generate(&self, schema: &Schema) -> Result<Generation> {
        self.options.patterns.validate()?;
        let template = self.options.template.as_deref().unwrap_or(DEFAULT_TEMPLATE);
        if !template.contains("{{ up }}") {
            return Err(Error::InvalidTemplate);
        }

        let mut generation = Generation::default();
        let driver = schema.driver;
        let mut sections: Vec<Section> = Vec::new();

        let mut date = self.options.date;
        for table in &schema.tables {
            let mut code = Code::default();
            let steps = self.table_steps(driver, table, &mut code, &mut generation.notes);
            sections.push(Section {
                kind: MigrationKind::Table,
                object: table.name.clone(),
                date,
                steps,
                code,
            });
        }

        if !self.options.skip_views {
            date = next_second(date);
            for view in &schema.views {
                sections.push(Section::raw(
                    MigrationKind::View,
                    &view.name,
                    date,
                    statement_step(&view.definition, 4),
                ));
            }
        }

        if !self.options.skip_procedures {
            date = next_second(date);
            for procedure in &schema.procedures {
                sections.push(Section::raw(
                    MigrationKind::Procedure,
                    &procedure.name,
                    date,
                    statement_step(&procedure.definition, 4),
                ));
            }
        }

        if !self.options.skip_foreign_keys {
            date = next_second(date);
            for table in schema.tables.iter().filter(|table| !table.foreign_keys.is_empty()) {
                let mut code = Code::default();
                let step = self.foreign_keys_step(table, &mut code);
                sections.push(Section {
                    kind: MigrationKind::ForeignKeys,
                    object: table.name.clone(),
                    date,
                    steps: vec![step],
                    code,
                });
            }
        }

        if self.options.squash {
            let name = schema.database.clone().unwrap_or_else(|| "database".to_owned());
            let mut code = Code::default();
            let mut steps = Vec::new();
            for section in sections {
                code.merge(&section.code);
                steps.extend(section.steps);
            }
            generation.files.push(MigrationFile {
                filename: filename(&self.options.patterns.table, self.options.date, &name),
                kind: MigrationKind::Squashed,
                object: name,
                contents: render(template, &code, &steps),
            });
        } else {
            for section in sections {
                let pattern = match section.kind {
                    MigrationKind::Table | MigrationKind::Squashed => &self.options.patterns.table,
                    MigrationKind::View => &self.options.patterns.view,
                    MigrationKind::Procedure => &self.options.patterns.procedure,
                    MigrationKind::ForeignKeys => &self.options.patterns.foreign_key,
                };
                generation.files.push(MigrationFile {
                    filename: filename(pattern, section.date, &section.object),
                    kind: section.kind,
                    contents: render(template, &section.code, &section.steps),
                    object: section.object,
                });
            }
        }

        Ok(generation)
    }

    /// Generate the migration of one table, without its foreign keys.
    #[must_use]
    pub fn table_migration(&self, driver: Driver, table: &Table) -> String {
        let mut code = Code::default();
        let mut notes = Vec::new();
        let steps = self.table_steps(driver, table, &mut code, &mut notes);
        render(
            self.options.template.as_deref().unwrap_or(DEFAULT_TEMPLATE),
            &code,
            &steps,
        )
    }

    /// Generate the migration that adds one table's foreign keys.
    #[must_use]
    pub fn foreign_keys_migration(&self, table: &Table) -> String {
        let mut code = Code::default();
        let step = self.foreign_keys_step(table, &mut code);
        render(
            self.options.template.as_deref().unwrap_or(DEFAULT_TEMPLATE),
            &code,
            &[step],
        )
    }

    /// Generate the migration of a view.
    #[must_use]
    pub fn view_migration(&self, view: &View) -> String {
        render(
            self.options.template.as_deref().unwrap_or(DEFAULT_TEMPLATE),
            &Code::default(),
            &[statement_step(&view.definition, 4)],
        )
    }

    /// Generate the migration of a stored procedure.
    #[must_use]
    pub fn procedure_migration(&self, procedure: &Procedure) -> String {
        render(
            self.options.template.as_deref().unwrap_or(DEFAULT_TEMPLATE),
            &Code::default(),
            &[statement_step(&procedure.definition, 4)],
        )
    }

    fn table_steps(&self, driver: Driver, table: &Table, code: &mut Code, notes: &mut Vec<Note>) -> Vec<Step> {
        let note = |notes: &mut Vec<Note>, message: String| {
            notes.push(Note {
                object: table.name.clone(),
                message,
            });
        };
        for message in &table.notes {
            note(notes, message.clone());
        }

        let raw_columns: BTreeSet<&str> = table
            .columns
            .iter()
            .filter(|column| matches!(column.kind, ColumnType::Raw(_)))
            .map(|column| column.name.as_str())
            .collect();
        for column in table
            .columns
            .iter()
            .filter(|column| raw_columns.contains(column.name.as_str()))
        {
            note(
                notes,
                format!(
                    "column `{}` has the type `{}`, which the schema builder has no method for; it is added with raw SQL",
                    column.name, column.db_type
                ),
            );
        }
        if driver.is_mysql() {
            for column in table
                .columns
                .iter()
                .filter(|column| matches!(column.kind, ColumnType::Timestamp(_)))
            {
                note(
                    notes,
                    format!(
                        "column `{}` is a MySQL `timestamp`; the schema builder's `timestamp` creates `datetime`",
                        column.name
                    ),
                );
            }
        }

        // The auto-incrementing column is the primary key, so the key needs no index of its own.
        let auto_increment: Vec<&str> = table
            .columns
            .iter()
            .filter(|column| column.auto_increment && column.kind.is_integer())
            .map(|column| column.name.as_str())
            .collect();
        let indexes: Vec<&Index> = table
            .indexes
            .iter()
            .filter(|index| {
                let implied = index.kind == IndexKind::Primary
                    && matches!(auto_increment.as_slice(), [only] if index.columns == [*only]);
                if index.kind == IndexKind::Primary && !auto_increment.is_empty() && !implied {
                    note(
                        notes,
                        "the auto-incrementing column isn't the whole primary key; the schema builder makes it the primary key"
                            .to_owned(),
                    );
                }
                !implied && !(index.kind == IndexKind::Primary && !auto_increment.is_empty())
            })
            .collect();
        let (builder_indexes, late_indexes): (Vec<&Index>, Vec<&Index>) = indexes
            .into_iter()
            .partition(|index| !index.columns.iter().any(|column| raw_columns.contains(column.as_str())));
        let chained = self.chainable_indexes(table, &builder_indexes);

        let mut lines = Vec::new();
        if self.options.use_db_collation
            && driver.is_mysql()
            && let Some(collation) = &table.collation
        {
            if let Some((charset, _)) = collation.split_once('_') {
                lines.push(format!("table.charset({});", literal(charset)));
            }
            lines.push(format!("table.collation({});", literal(collation)));
        }
        if let Some(comment) = &table.comment {
            lines.push(format!("table.comment({});", literal(comment)));
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }

        let columns: Vec<&Column> = table
            .columns
            .iter()
            .filter(|column| !raw_columns.contains(column.name.as_str()))
            .collect();
        let mut index = 0;
        while index < columns.len() {
            let column = columns[index];
            if let Some(next) = columns.get(index + 1)
                && let Some(precision) = timestamps(column, next, &chained)
            {
                lines.push(match precision {
                    Some(precision) => format!("table.timestamps().precision({precision});"),
                    None => "table.timestamps();".to_owned(),
                });
                index += 2;
                continue;
            }
            lines.push(self.column_line(driver, column, chained.get(column.name.as_str()).copied(), code));
            index += 1;
        }

        let separate: Vec<&&Index> = builder_indexes
            .iter()
            .filter(|index| !chained.values().any(|chained| std::ptr::eq(*chained, **index)))
            .collect();
        if !separate.is_empty() {
            lines.push(String::new());
            for index in separate {
                lines.push(self.index_line(table, index));
            }
        }

        let base = if self.options.with_has_table { 8 } else { 4 };
        let mut steps = vec![Step::new(schema_call("create", &table.name, &lines, base))];

        for column in table
            .columns
            .iter()
            .filter(|column| raw_columns.contains(column.name.as_str()))
        {
            for sql in raw_column_sql(driver, &table.name, column, self.options.use_db_collation) {
                steps.push(statement_step(&sql, base));
            }
        }
        if !late_indexes.is_empty() {
            let lines: Vec<String> = late_indexes.iter().map(|index| self.index_line(table, index)).collect();
            steps.push(Step::new(schema_call("alter", &table.name, &lines, base)));
        }
        for statement in &table.raw_statements {
            steps.push(statement_step(statement, base));
        }

        if self.options.with_has_table {
            let guard = format!("!tx.schema().has_table({}).await?", literal(&table.name));
            for step in &mut steps {
                step.guard = Some(guard.clone());
            }
        }
        steps
    }

    /// The single-column indexes that chain onto their column, such as `.unique()`, by column.
    fn chainable_indexes<'a>(&self, table: &Table, indexes: &[&'a Index]) -> BTreeMap<&'a str, &'a Index> {
        let mut chained = BTreeMap::new();
        for index in indexes {
            let [column] = index.columns.as_slice() else {
                continue;
            };
            if index.algorithm.is_some() || !self.keeps_default_index_name(table, index) {
                continue;
            }
            chained.entry(column.as_str()).or_insert(*index);
        }
        chained
    }

    /// Whether the index needs no name in the migration: its name is empty or the framework's
    /// conventional one, or `default_index_names` is on.
    fn keeps_default_index_name(&self, table: &Table, index: &Index) -> bool {
        self.options.default_index_names
            || index.kind == IndexKind::Primary
            || index.name.is_empty()
            || index.name == conventional_name(&table.name, &index.columns, index.kind.suffix())
    }

    fn index_line(&self, table: &Table, index: &Index) -> String {
        let method = match index.kind {
            IndexKind::Primary => "primary",
            IndexKind::Unique => "unique",
            IndexKind::Index => "index",
            IndexKind::FullText => "full_text",
            IndexKind::Spatial => "spatial_index",
        };
        let mut line = format!("table.{method}({})", columns_literal(&index.columns));
        if !self.keeps_default_index_name(table, index) {
            let _ = write!(line, ".name({})", literal(&index.name));
        }
        if let Some(algorithm) = &index.algorithm {
            let _ = write!(line, ".algorithm({})", literal(algorithm));
        }
        line.push(';');
        line
    }

    fn column_line(&self, driver: Driver, column: &Column, chained: Option<&Index>, code: &mut Code) -> String {
        let name = literal(&column.name);
        let mut modifiers: Vec<String> = Vec::new();
        let call = match &column.kind {
            ColumnType::Integer(size) if column.auto_increment => {
                if driver.supports_unsigned() && !column.unsigned {
                    modifiers.push("auto_increment()".to_owned());
                    format!("{}({name})", integer_method(*size))
                } else if column.name == "id" && (*size == IntegerSize::Big || driver == Driver::Sqlite) {
                    "id()".to_owned()
                } else {
                    format!("{}({name})", increments_method(*size))
                }
            }
            ColumnType::Integer(size) => {
                if column.unsigned && driver.supports_unsigned() {
                    modifiers.push("unsigned()".to_owned());
                }
                format!("{}({name})", integer_method(*size))
            }
            ColumnType::String(length)
                if column.name == "remember_token" && *length == 100 && is_plain_nullable(column) =>
            {
                "remember_token()".to_owned()
            }
            ColumnType::Char(length) | ColumnType::String(length) => {
                if *length != 255 {
                    modifiers.push(format!("length({length})"));
                }
                let method = if matches!(column.kind, ColumnType::Char(_)) {
                    "char"
                } else {
                    "string"
                };
                format!("{method}({name})")
            }
            ColumnType::Text(size) => format!(
                "{}({name})",
                match size {
                    TextSize::Tiny => "tiny_text",
                    TextSize::Text => "text",
                    TextSize::Medium => "medium_text",
                    TextSize::Long => "long_text",
                }
            ),
            ColumnType::Float(precision) => {
                if *precision != 53 {
                    modifiers.push(format!("precision({precision})"));
                }
                format!("float({name})")
            }
            ColumnType::Double => format!("double({name})"),
            ColumnType::Decimal { total, places } => format!("decimal({name}, {total}, {places})"),
            ColumnType::Boolean => format!("boolean({name})"),
            ColumnType::Enum(values) => format!("enumeration({name}, {})", list_literal(values)),
            ColumnType::Set(values) => format!("set({name}, {})", list_literal(values)),
            ColumnType::Json => format!("json({name})"),
            ColumnType::Jsonb => format!("jsonb({name})"),
            ColumnType::Date => format!("date({name})"),
            ColumnType::DateTime(precision) => {
                push_precision(&mut modifiers, *precision);
                format!("date_time({name})")
            }
            ColumnType::Time { precision, time_zone } => {
                push_precision(&mut modifiers, *precision);
                format!("{}({name})", if *time_zone { "time_tz" } else { "time" })
            }
            ColumnType::Timestamp(precision) => {
                push_precision(&mut modifiers, *precision);
                if column.name == "deleted_at" && is_plain_nullable(column) {
                    "soft_deletes()".to_owned()
                } else {
                    format!("timestamp({name})")
                }
            }
            ColumnType::Year => format!("year({name})"),
            ColumnType::Binary { length, fixed } => {
                if let Some(length) = length {
                    modifiers.push(format!("length({length})"));
                }
                if *fixed && length.is_some() {
                    modifiers.push("fixed()".to_owned());
                }
                format!("binary({name})")
            }
            ColumnType::Uuid => format!("uuid({name})"),
            ColumnType::Geometry => format!("geometry({name})"),
            ColumnType::Geography => format!("geography({name})"),
            ColumnType::Vector(dimensions) => format!("vector({name}, {dimensions})"),
            ColumnType::Raw(_) => format!("string({name})"),
        };
        let shortcut = matches!(call.as_str(), "remember_token()" | "soft_deletes()" | "id()");

        if self.options.use_db_collation && column.kind.is_textual() {
            if driver.is_mysql()
                && let Some(charset) = &column.charset
            {
                modifiers.push(format!("charset({})", literal(charset)));
            }
            if let Some(collation) = &column.collation {
                modifiers.push(format!("collation({})", literal(collation)));
            }
        }
        if column.nullable && column.generated.is_none() && !shortcut {
            modifiers.push("nullable()".to_owned());
        }
        if column.generated.is_none()
            && let Some(default) = &column.default
        {
            modifiers.push(default_modifier(&column.kind, default, code));
        }
        if column.on_update_current && column.kind.is_temporal() {
            modifiers.push("use_current_on_update()".to_owned());
        }
        match &column.generated {
            Some(Generated::Virtual(expression)) => {
                modifiers.push(format!("virtual_as({})", code.raw_expression(expression)));
            }
            Some(Generated::Stored(expression)) => {
                modifiers.push(format!("stored_as({})", code.raw_expression(expression)));
            }
            None => {}
        }
        if let Some(index) = chained {
            modifiers.push(
                match index.kind {
                    IndexKind::Primary => "primary()",
                    IndexKind::Unique => "unique()",
                    IndexKind::Index => "index()",
                    IndexKind::FullText => "full_text()",
                    IndexKind::Spatial => "spatial_index()",
                }
                .to_owned(),
            );
        }
        if let Some(comment) = &column.comment {
            modifiers.push(format!("comment({})", literal(comment)));
        }

        let mut line = format!("table.{call}");
        for modifier in modifiers {
            line.push('.');
            line.push_str(&modifier);
        }
        line.push(';');
        line
    }

    fn foreign_keys_step(&self, table: &Table, code: &mut Code) -> Step {
        let lines: Vec<String> = table
            .foreign_keys
            .iter()
            .map(|key| self.foreign_key_line(table, key, code))
            .collect();
        Step::new(schema_call("alter", &table.name, &lines, 4))
    }

    fn foreign_key_line(&self, table: &Table, key: &ForeignKey, code: &mut Code) -> String {
        let mut line = format!(
            "table.foreign({}).references({}, {})",
            columns_literal(&key.columns),
            literal(&key.foreign_table),
            columns_literal(&key.foreign_columns)
        );
        if let Some(name) = &key.name
            && !self.options.default_fk_names
            && *name != conventional_name(&table.name, &key.columns, "foreign")
        {
            let _ = write!(line, ".name({})", literal(name));
        }
        for (event, action) in [("delete", key.on_delete), ("update", key.on_update)] {
            let shortcut = match action {
                ReferentialAction::Cascade => Some("cascade"),
                ReferentialAction::Restrict => Some("restrict"),
                ReferentialAction::SetNull => Some("null"),
                ReferentialAction::NoAction => None,
                ReferentialAction::SetDefault => {
                    code.referential_action = true;
                    let _ = write!(line, ".on_{event}(ReferentialAction::SetDefault)");
                    None
                }
            };
            if let Some(shortcut) = shortcut {
                let _ = write!(line, ".{shortcut}_on_{event}()");
            }
        }
        line.push(';');
        line
    }
}

/// One migration's worth of steps before it's written.
struct Section {
    kind: MigrationKind,
    object: String,
    date: DateTime,
    steps: Vec<Step>,
    code: Code,
}

impl Section {
    fn raw(kind: MigrationKind, object: &str, date: DateTime, step: Step) -> Self {
        Self {
            kind,
            object: object.to_owned(),
            date,
            steps: vec![step],
            code: Code::default(),
        }
    }
}

/// One awaited expression in `migrate`, indented for the function body, optionally run only when
/// `guard` holds.
#[derive(Clone, Debug)]
struct Step {
    expression: String,
    guard: Option<String>,
    /// Whether the expression's output is `laravel::Result<()>`, so it may end `migrate`.
    unit: bool,
}

impl Step {
    const fn new(expression: String) -> Self {
        Self {
            expression,
            guard: None,
            unit: true,
        }
    }
}

/// The imports a migration needs.
#[derive(Clone, Copy, Debug, Default)]
struct Code {
    raw: bool,
    assert_sql_safe: bool,
    referential_action: bool,
}

impl Code {
    const fn merge(&mut self, other: &Self) {
        self.raw |= other.raw;
        self.assert_sql_safe |= other.assert_sql_safe;
        self.referential_action |= other.referential_action;
    }

    /// `db::raw!("..")` for a SQL expression. SQL with `{`, `}` or `?`, which `raw!` reads as
    /// bindings, goes through `AssertSqlSafe` so it's copied as written.
    fn raw_expression(&mut self, expression: &str) -> String {
        self.raw = true;
        if expression.contains(['{', '}', '?']) {
            self.assert_sql_safe = true;
            format!("db::raw!(AssertSqlSafe({}))", literal(expression))
        } else {
            format!("db::raw!({})", literal(expression))
        }
    }

    fn imports(&self) -> String {
        let mut lines = vec!["use laravel::db::AnyTransaction;"];
        if self.raw {
            lines.insert(0, "use laravel::db;");
        }
        if self.referential_action {
            lines.push("use laravel::db::schema::ReferentialAction;");
        }
        if self.assert_sql_safe {
            lines.push("use laravel::db::sqlx::AssertSqlSafe;");
        }
        lines.join("\n")
    }
}

/// Write the migration: the imports and the steps in the template.
fn render(template: &str, code: &Code, steps: &[Step]) -> String {
    let body = match steps {
        [] => "    Ok(())".to_owned(),
        [only] if only.guard.is_none() && only.unit => format!("    {}", only.expression),
        steps => {
            let mut body = String::new();
            let mut index = 0;
            while index < steps.len() {
                if let Some(guard) = &steps[index].guard {
                    // Consecutive steps with the same guard share one `if`.
                    let _ = writeln!(body, "    if {guard} {{");
                    while index < steps.len() && steps[index].guard.as_ref() == Some(guard) {
                        let _ = writeln!(body, "        {}?;", steps[index].expression);
                        index += 1;
                    }
                    body.push_str("    }\n\n");
                } else {
                    let _ = writeln!(body, "    {}?;\n", steps[index].expression);
                    index += 1;
                }
            }
            body.push_str("    Ok(())");
            body
        }
    };
    let rendered = template
        .replace("{{ use }}", &code.imports())
        .replace("{{ up }}", &body);
    if rendered.ends_with('\n') {
        rendered
    } else {
        format!("{rendered}\n")
    }
}

/// `tx.schema().create(..)` or `.alter(..)` with the blueprint `lines`, for a statement that
/// starts `base` spaces in.
fn schema_call(method: &str, table: &str, lines: &[String], base: usize) -> String {
    let indent = " ".repeat(base);
    format!(
        "tx.schema()\n{indent}    .{method}({}, |table| {{\n{}{indent}    }})\n{indent}    .await",
        literal(table),
        block(lines, base + 8),
    )
}

/// A step that runs a statement as written, such as a view's `CREATE VIEW`.
fn statement_step(sql: &str, base: usize) -> Step {
    let indent = " ".repeat(base);
    Step {
        expression: format!(
            "tx.query({})\n{indent}    .unprepared()\n{indent}    .await",
            raw_literal(sql)
        ),
        guard: None,
        unit: false,
    }
}

/// The SQL that adds a column whose type the schema builder has no method for.
fn raw_column_sql(driver: Driver, table: &str, column: &Column, collation: bool) -> Vec<String> {
    let table_name = driver.quote_qualified(table);
    let mut sql = format!(
        "ALTER TABLE {table_name} ADD COLUMN {} {}",
        driver.quote(&column.name),
        column.db_type
    );
    if collation && let Some(name) = &column.collation {
        let _ = write!(
            sql,
            " COLLATE {}",
            if driver.is_mysql() {
                name.clone()
            } else {
                driver.quote(name)
            }
        );
    }
    match &column.generated {
        Some(Generated::Stored(expression)) => {
            let _ = write!(sql, " GENERATED ALWAYS AS ({expression}) STORED");
        }
        Some(Generated::Virtual(expression)) => {
            let _ = write!(sql, " GENERATED ALWAYS AS ({expression}) VIRTUAL");
        }
        None => {
            if !column.nullable {
                sql.push_str(" NOT NULL");
            }
            if let Some(default) = &column.raw_default
                && !(driver == Driver::MariaDb && default.eq_ignore_ascii_case("null"))
            {
                let default = if driver == Driver::MySql
                    && !default.starts_with('(')
                    && column
                        .default
                        .as_ref()
                        .is_some_and(|value| matches!(value, DefaultValue::Text(_)))
                {
                    format!("'{}'", default.replace('\'', "''"))
                } else {
                    default.clone()
                };
                let _ = write!(sql, " DEFAULT {default}");
            }
        }
    }
    let mut statements = Vec::new();
    match (&column.comment, driver) {
        (Some(comment), Driver::MySql | Driver::MariaDb) => {
            let _ = write!(sql, " COMMENT '{}'", comment.replace('\'', "''"));
            statements.push(sql);
        }
        (Some(comment), Driver::Postgres) => {
            statements.push(sql);
            statements.push(format!(
                "COMMENT ON COLUMN {table_name}.{} IS '{}'",
                driver.quote(&column.name),
                comment.replace('\'', "''")
            ));
        }
        _ => statements.push(sql),
    }
    statements
}

fn default_modifier(kind: &ColumnType, default: &DefaultValue, code: &mut Code) -> String {
    match default {
        DefaultValue::Integer(value) => {
            if let Ok(value) = i32::try_from(*value) {
                format!("default({value})")
            } else if let Ok(value) = i64::try_from(*value) {
                format!("default({value}_i64)")
            } else {
                format!("default({})", literal(&value.to_string()))
            }
        }
        DefaultValue::Float(value) => {
            if is_float_literal(value)
                && !matches!(kind, ColumnType::Char(_) | ColumnType::String(_) | ColumnType::Text(_))
            {
                format!("default({value})")
            } else {
                format!("default({})", literal(value))
            }
        }
        DefaultValue::Boolean(value) => format!("default({value})"),
        DefaultValue::Text(value) => format!("default({})", literal(value)),
        DefaultValue::CurrentTimestamp if kind.is_temporal() => "use_current()".to_owned(),
        DefaultValue::CurrentTimestamp => format!("default({})", code.raw_expression("CURRENT_TIMESTAMP")),
        DefaultValue::Expression(expression) => format!("default({})", code.raw_expression(expression)),
    }
}

/// Whether `value` is a Rust float literal as written, such as `8.50`.
fn is_float_literal(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    let mut parts = digits.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let fraction = parts.next().unwrap_or_default();
    !whole.is_empty()
        && !fraction.is_empty()
        && whole.bytes().all(|byte| byte.is_ascii_digit())
        && fraction.bytes().all(|byte| byte.is_ascii_digit())
}

/// The precision of `created_at` and `updated_at` when the two columns are what `timestamps()`
/// creates: nullable timestamps of the same precision with nothing else set. `Some(None)` is the
/// connection's default precision.
fn timestamps(created: &Column, updated: &Column, chained: &BTreeMap<&str, &Index>) -> Option<Option<u8>> {
    if created.name != "created_at" || updated.name != "updated_at" {
        return None;
    }
    let plain = |column: &Column| is_plain_nullable(column) && !chained.contains_key(column.name.as_str());
    match (&created.kind, &updated.kind) {
        (ColumnType::Timestamp(a), ColumnType::Timestamp(b)) if a == b && plain(created) && plain(updated) => {
            Some(a.filter(|precision| *precision != 6))
        }
        _ => None,
    }
}

/// Whether the column is nullable and has nothing else set, as the framework's shortcut methods
/// create it.
fn is_plain_nullable(column: &Column) -> bool {
    column.nullable
        && column.default.is_none()
        && column.comment.is_none()
        && column.generated.is_none()
        && !column.on_update_current
        && column.collation.is_none()
        && column.charset.is_none()
}

fn push_precision(modifiers: &mut Vec<String>, precision: Option<u8>) {
    if let Some(precision) = precision
        && precision != 6
    {
        modifiers.push(format!("precision({precision})"));
    }
}

const fn integer_method(size: IntegerSize) -> &'static str {
    match size {
        IntegerSize::Tiny => "tiny_integer",
        IntegerSize::Small => "small_integer",
        IntegerSize::Medium => "medium_integer",
        IntegerSize::Integer => "integer",
        IntegerSize::Big => "big_integer",
    }
}

const fn increments_method(size: IntegerSize) -> &'static str {
    match size {
        IntegerSize::Tiny => "tiny_increments",
        IntegerSize::Small => "small_increments",
        IntegerSize::Medium => "medium_increments",
        IntegerSize::Integer => "increments",
        IntegerSize::Big => "big_increments",
    }
}

/// Indent each line by `spaces`, leaving blank lines empty, with a trailing newline.
fn block(lines: &[String], spaces: usize) -> String {
    let indent = " ".repeat(spaces);
    let mut out = String::new();
    for line in lines {
        if line.is_empty() {
            out.push('\n');
        } else {
            let _ = writeln!(out, "{indent}{line}");
        }
    }
    out
}

/// A Rust string literal.
fn literal(text: &str) -> String {
    format!("{text:?}")
}

/// A raw Rust string literal, with as many `#` as the text needs.
fn raw_literal(text: &str) -> String {
    let mut hashes = 0;
    let mut run: Option<usize> = None;
    for ch in text.chars() {
        match (ch, run) {
            ('"', _) => run = Some(0),
            ('#', Some(count)) => {
                run = Some(count + 1);
                hashes = hashes.max(count + 1);
            }
            _ => run = None,
        }
    }
    let fence = if text.contains('"') {
        "#".repeat(hashes + 1)
    } else {
        String::new()
    };
    format!("r{fence}\"{text}\"{fence}")
}

/// `"id"` for one column, `["a", "b"]` for several.
fn columns_literal(columns: &[String]) -> String {
    match columns {
        [only] => literal(only),
        columns => list_literal(columns),
    }
}

fn list_literal(values: &[String]) -> String {
    format!(
        "[{}]",
        values.iter().map(|value| literal(value)).collect::<Vec<_>>().join(", ")
    )
}

fn next_second(date: DateTime) -> DateTime {
    date.checked_add(1.second()).unwrap_or(date)
}

/// The filename for `pattern`, `date` and the object `name`.
#[must_use]
pub fn filename(pattern: &str, date: DateTime, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    pattern
        .replace("[datetime]", &date.strftime(DATETIME_FORMAT).to_string())
        .replace("[name]", &safe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_literals_fence_quotes_and_hashes() {
        assert_eq!(raw_literal("select 1"), "r\"select 1\"");
        assert_eq!(raw_literal("select \"a\""), "r#\"select \"a\"\"#");
        assert_eq!(raw_literal("x \"# y"), "r##\"x \"# y\"##");
    }

    #[test]
    fn names_files() {
        let date = jiff::civil::date(2026, 12, 2).at(10, 30, 0, 0);
        assert_eq!(
            filename("[datetime]_create_[name]_table.rs", date, "analytics.events"),
            "2026_12_02_103000_create_analytics_events_table.rs"
        );
    }
}
