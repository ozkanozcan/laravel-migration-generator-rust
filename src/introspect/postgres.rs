//! PostgreSQL introspection, from `pg_catalog`.
//!
//! The queries read the tables and views of the schemas on the search path. A table outside the
//! current schema keeps its schema in its name, such as `analytics.events`. Every value is cast
//! to text.

use super::{Database, IntrospectOptions, Row, fit_default, is_current_time, number, strip_outer_parens};
use crate::error::Result;
use crate::model::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generated, Index, IndexKind, Procedure, ReferentialAction,
    Schema, Table, View,
};
use crate::types::{map_type, split_top_level, unquote_literal};

/// The current database's name.
pub const DATABASE: &str = "select current_database()::text as name";

/// The tables of the schemas on the search path.
pub const TABLES: &str = "select c.relname::text as name, n.nspname::text as schema, \
     (n.nspname = current_schema())::text as is_current, obj_description(c.oid, 'pg_class')::text as comment \
     from pg_class c join pg_namespace n on n.oid = c.relnamespace \
     where c.relkind in ('r', 'p') and not c.relispartition and n.nspname = any(current_schemas(false)) \
     order by n.nspname, c.relname";

/// A table's columns. Binds the quoted table name.
pub const COLUMNS: &str = "select a.attname::text as name, format_type(a.atttypid, a.atttypmod)::text as type_name, \
     t.typtype::text as typtype, (not a.attnotnull)::text as nullable, \
     case when a.attgenerated = '' then pg_get_expr(d.adbin, d.adrelid) end::text as default_value, \
     case when a.attgenerated <> '' then pg_get_expr(d.adbin, d.adrelid) end::text as generation, \
     a.attgenerated::text as generated_kind, a.attidentity::text as identity, \
     col_description(a.attrelid, a.attnum)::text as comment, \
     case when a.attcollation <> t.typcollation then co.collname end::text as collation \
     from pg_attribute a join pg_type t on t.oid = a.atttypid \
     left join pg_attrdef d on d.adrelid = a.attrelid and d.adnum = a.attnum \
     left join pg_collation co on co.oid = a.attcollation \
     where a.attrelid = to_regclass($1) and a.attnum > 0 and not a.attisdropped order by a.attnum";

/// A table's indexes with their columns, method and `create index` statement. Binds the quoted
/// table name.
pub const INDEXES: &str = "select ic.relname::text as name, \
     (select string_agg(coalesce(a.attname::text, ''), ',' order by k.position) \
     from unnest(i.indkey::int2[]) with ordinality as k(attnum, position) \
     left join pg_attribute a on a.attrelid = i.indrelid and a.attnum = k.attnum) as columns, \
     i.indisunique::text as is_unique, i.indisprimary::text as is_primary, am.amname::text as method, \
     (i.indexprs is not null)::text as has_expressions, (i.indpred is not null)::text as is_partial, \
     pg_get_indexdef(i.indexrelid)::text as definition \
     from pg_index i join pg_class ic on ic.oid = i.indexrelid join pg_am am on am.oid = ic.relam \
     where i.indrelid = to_regclass($1) order by ic.relname";

/// A table's foreign keys, one row per constraint. Binds the quoted table name.
pub const FOREIGN_KEYS: &str = "select c.conname::text as name, \
     string_agg(la.attname::text, ',' order by k.ord) as columns, fn.nspname::text as foreign_schema, \
     (fn.nspname = current_schema())::text as is_current, fc.relname::text as foreign_table, \
     string_agg(fa.attname::text, ',' order by k.ord) as foreign_columns, \
     c.confupdtype::text as on_update, c.confdeltype::text as on_delete \
     from pg_constraint c join pg_class fc on fc.oid = c.confrelid \
     join pg_namespace fn on fn.oid = fc.relnamespace \
     join lateral unnest(c.conkey) with ordinality as k(num, ord) on true \
     join pg_attribute la on la.attrelid = c.conrelid and la.attnum = k.num \
     join pg_attribute fa on fa.attrelid = c.confrelid and fa.attnum = c.confkey[k.ord] \
     where c.contype = 'f' and c.conrelid = to_regclass($1) \
     group by c.conname, fn.nspname, fc.relname, c.confupdtype, c.confdeltype order by c.conname";

/// A table's check constraints, which hold the values of `enumeration` columns. Binds the quoted
/// table name.
pub const CHECKS: &str = "select conname::text as name, pg_get_constraintdef(oid)::text as definition \
     from pg_constraint where contype = 'c' and conrelid = to_regclass($1) order by conname";

/// The views of the schemas on the search path.
pub const VIEWS: &str = "select viewname::text as name, schemaname::text as schema, \
     (schemaname = current_schema())::text as is_current, definition::text as definition from pg_views \
     where schemaname = any(current_schemas(false)) order by schemaname, viewname";

/// The procedures of the schemas on the search path, with their `CREATE PROCEDURE`.
pub const PROCEDURES: &str = "select p.proname::text as name, pg_get_functiondef(p.oid)::text as definition \
     from pg_proc p join pg_namespace n on n.oid = p.pronamespace \
     where p.prokind = 'p' and n.nspname = any(current_schemas(false)) order by p.proname";

pub(super) async fn introspect<D: Database>(db: &mut D, options: &IntrospectOptions) -> Result<Schema> {
    let mut schema = Schema::new(Driver::Postgres);
    schema.database = db
        .select(DATABASE, &[])
        .await?
        .first()
        .and_then(|row| row.non_empty("name"));

    for row in db.select(TABLES, &[]).await? {
        let name = qualified(&row)?;
        if !options.selects(&name) {
            continue;
        }
        let binding = [Driver::Postgres.quote_qualified(&name)];
        let columns = db.select(COLUMNS, &binding).await?;
        let indexes = db.select(INDEXES, &binding).await?;
        let foreign_keys = db.select(FOREIGN_KEYS, &binding).await?;
        let checks = db.select(CHECKS, &binding).await?;
        let mut table = table(&name, &columns, &indexes, &foreign_keys, &checks)?;
        table.comment = row.non_empty("comment");
        schema.tables.push(table);
    }

    if options.views {
        for row in db.select(VIEWS, &[]).await? {
            let name = qualified(&row)?;
            if options.selects(&name) {
                schema
                    .views
                    .push(view(&name, row.get("definition").unwrap_or_default()));
            }
        }
    }

    if options.procedures {
        for row in db.select(PROCEDURES, &[]).await? {
            schema.procedures.push(Procedure {
                name: row.text("name")?,
                definition: row.text("definition")?.trim().to_owned(),
            });
        }
    }

    Ok(schema)
}

/// The name of a table or view, qualified with its schema when it isn't the current schema.
fn qualified(row: &Row) -> Result<String> {
    let name = row.text("name")?;
    match row.get("schema") {
        Some(schema) if !row.flag("is_current") => Ok(format!("{schema}.{name}")),
        _ => Ok(name),
    }
}

/// Build a table from the rows of [`COLUMNS`], [`INDEXES`], [`FOREIGN_KEYS`] and [`CHECKS`].
///
/// # Errors
///
/// Returns an error when a row lacks a column that the queries select.
pub fn table(name: &str, columns: &[Row], indexes: &[Row], foreign_keys: &[Row], checks: &[Row]) -> Result<Table> {
    let mut table = Table::new(name);
    let definitions: Vec<String> = checks
        .iter()
        .filter_map(|row| row.get("definition").map(str::to_owned))
        .collect();

    for row in columns {
        let mut column = column(row)?;
        if matches!(column.kind, ColumnType::String(_))
            && let Some(values) = definitions
                .iter()
                .find_map(|definition| enum_values(&column.name, definition))
        {
            column.kind = ColumnType::Enum(values);
        }
        if matches!(row.get("typtype"), Some("e" | "d")) {
            table.notes.push(format!(
                "column `{}` uses the user-defined type `{}`, which must exist before the migration runs",
                column.name, column.db_type
            ));
        }
        table.columns.push(column);
    }

    for row in indexes {
        let index_name = row.text("name")?;
        if row.flag("has_expressions") || row.flag("is_partial") {
            match row.non_empty("definition") {
                Some(definition) => {
                    table.raw_statements.push(definition);
                    table.notes.push(format!(
                        "index `{index_name}` has expressions or a condition, created with raw SQL"
                    ));
                }
                None => table.notes.push(format!("index `{index_name}` was skipped")),
            }
            continue;
        }
        let columns: Vec<String> = row
            .get("columns")
            .unwrap_or_default()
            .split(',')
            .map(str::to_owned)
            .collect();
        let method = row.get("method").unwrap_or("btree").to_ascii_lowercase();
        let spatial = method == "gist"
            && columns.iter().all(|column| {
                table
                    .column(column)
                    .is_some_and(|column| matches!(column.kind, ColumnType::Geometry | ColumnType::Geography))
            });
        let kind = if row.flag("is_primary") {
            IndexKind::Primary
        } else if spatial {
            IndexKind::Spatial
        } else if row.flag("is_unique") {
            IndexKind::Unique
        } else {
            IndexKind::Index
        };
        table.indexes.push(Index {
            name: if kind == IndexKind::Primary {
                String::new()
            } else {
                index_name
            },
            columns,
            kind,
            algorithm: (method != "btree" && kind != IndexKind::Spatial).then_some(method),
        });
    }

    for row in foreign_keys {
        let list =
            |column: &str| -> Result<Vec<String>> { Ok(row.text(column)?.split(',').map(str::to_owned).collect()) };
        let foreign_table = row.text("foreign_table")?;
        let foreign_table = match row.get("foreign_schema") {
            Some(schema) if !row.flag("is_current") => format!("{schema}.{foreign_table}"),
            _ => foreign_table,
        };
        table.foreign_keys.push(ForeignKey {
            name: row.non_empty("name"),
            columns: list("columns")?,
            foreign_table,
            foreign_columns: list("foreign_columns")?,
            on_update: ReferentialAction::parse(row.get("on_update").unwrap_or_default())
                .unwrap_or(ReferentialAction::NoAction),
            on_delete: ReferentialAction::parse(row.get("on_delete").unwrap_or_default())
                .unwrap_or(ReferentialAction::NoAction),
        });
    }

    Ok(table)
}

/// Build a column from a row of [`COLUMNS`].
///
/// # Errors
///
/// Returns an error when the row has no name or type.
pub fn column(row: &Row) -> Result<Column> {
    let type_name = row.text("type_name")?;
    let (kind, _) = map_type(Driver::Postgres, &type_name);
    let mut column = Column::new(row.text("name")?, kind);
    column.db_type = type_name;
    column.nullable = row.flag("nullable");
    column.comment = row.non_empty("comment");
    column.collation = row.non_empty("collation");
    column.raw_default = row.non_empty("default_value");

    let sequence = column
        .raw_default
        .as_deref()
        .is_some_and(|default| default.trim_start().to_ascii_lowercase().starts_with("nextval("));
    column.auto_increment = matches!(row.get("identity"), Some("a" | "d")) || sequence;
    column.generated = match (row.get("generated_kind"), row.non_empty("generation")) {
        (Some("s"), Some(expression)) => Some(Generated::Stored(expression)),
        (Some("v"), Some(expression)) => Some(Generated::Virtual(expression)),
        _ => None,
    };
    if !sequence {
        column.default = column
            .raw_default
            .as_deref()
            .and_then(parse_default)
            .map(|value| fit_default(&column.kind, value));
    }
    Ok(column)
}

/// Parse a default as `pg_get_expr` prints it, such as `'draft'::character varying`, `0`,
/// `true` or `now()`.
#[must_use]
pub fn parse_default(raw: &str) -> Option<DefaultValue> {
    let text = strip_outer_parens(raw);
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("nextval(") || lower == "null" || lower.starts_with("null::") {
        return None;
    }
    if text.starts_with('\'')
        && let Some((literal, cast)) = split_cast(text)
        && let Some(value) = unquote_literal(literal)
        && cast.is_none_or(|cast| !cast.contains('('))
    {
        return Some(DefaultValue::Text(value));
    }
    let uncast = split_cast(text).map_or(text, |(value, _)| value);
    if let Some(value) = number(strip_outer_parens(uncast)) {
        return Some(value);
    }
    match lower.as_str() {
        "true" => return Some(DefaultValue::Boolean(true)),
        "false" => return Some(DefaultValue::Boolean(false)),
        _ => {}
    }
    if is_current_time(text) && !text.contains('\'') {
        return Some(DefaultValue::CurrentTimestamp);
    }
    Some(DefaultValue::Expression(text.to_owned()))
}

/// Split `value::type` at its first top-level cast.
fn split_cast(text: &str) -> Option<(&str, Option<&str>)> {
    let mut quote = false;
    let mut depth = 0usize;
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' => quote = !quote,
            b'(' if !quote => depth += 1,
            b')' if !quote => depth = depth.saturating_sub(1),
            b':' if !quote && depth == 0 && bytes.get(index + 1) == Some(&b':') => {
                return Some((&text[..index], Some(&text[index + 2..])));
            }
            _ => {}
        }
        index += 1;
    }
    Some((text, None))
}

/// The allowed values of `column`, when `definition` is a check constraint that limits it to a
/// list, as the framework's `enumeration` writes it.
#[must_use]
pub fn enum_values(column: &str, definition: &str) -> Option<Vec<String>> {
    let lower = definition.to_ascii_lowercase();
    let mentions = [
        format!("(({column})"),
        format!("({column})::"),
        format!("({column} "),
        format!("(\"{column}\""),
        format!("{column} in ("),
    ]
    .iter()
    .any(|needle| lower.contains(&needle.to_ascii_lowercase()));
    if !mentions {
        return None;
    }
    let list = if let Some(start) = lower.find("array[") {
        let start = start + "array[".len();
        let end = start + lower[start..].find(']')?;
        &definition[start..end]
    } else {
        let start = lower.find(" in (")? + " in (".len();
        let end = start + lower[start..].find(')')?;
        &definition[start..end]
    };
    let values: Option<Vec<String>> = split_top_level(list, ',')
        .iter()
        .map(|item| {
            let item = item.trim();
            let literal = split_cast(item).map_or(item, |(value, _)| value);
            unquote_literal(literal)
        })
        .collect();
    values.filter(|values| !values.is_empty())
}

/// Build a view's `CREATE VIEW` from `pg_views.definition`.
#[must_use]
pub fn view(name: &str, definition: &str) -> View {
    let body = definition.trim().trim_end_matches(';').trim();
    View {
        name: name.to_owned(),
        definition: format!("CREATE VIEW {} AS {body}", Driver::Postgres.quote_qualified(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::IntegerSize;

    fn row(pairs: &[(&str, Option<&str>)]) -> Row {
        Row::from_pairs(pairs.iter().copied())
    }

    fn column_row(name: &str, type_name: &str, nullable: &str, default: Option<&str>) -> Row {
        row(&[
            ("name", Some(name)),
            ("type_name", Some(type_name)),
            ("typtype", Some("b")),
            ("nullable", Some(nullable)),
            ("default_value", default),
            ("generation", None),
            ("generated_kind", Some("")),
            ("identity", Some("")),
            ("comment", None),
            ("collation", None),
        ])
    }

    // Rows in the form `pg_catalog` returns them for the framework's own migration of:
    // posts (id bigserial primary key, status varchar(255) check (status in ('draft','live')) default 'draft',
    // body text, score numeric(8,2) default 0, meta jsonb default '{}', published_at timestamp(0) without time zone
    // default now(), author_id bigint references users (id) on delete set null, tags text[]).
    #[test]
    fn builds_a_table_from_catalog_rows() {
        let columns = [
            column_row("id", "bigint", "false", Some("nextval('posts_id_seq'::regclass)")),
            column_row(
                "status",
                "character varying(255)",
                "false",
                Some("'draft'::character varying"),
            ),
            column_row("body", "text", "true", None),
            column_row("score", "numeric(8,2)", "false", Some("0")),
            column_row("meta", "jsonb", "false", Some("'{}'::jsonb")),
            column_row("published_at", "timestamp(0) without time zone", "true", Some("now()")),
            column_row("author_id", "bigint", "true", None),
            column_row("tags", "text[]", "true", None),
        ];
        let indexes = [
            row(&[
                ("name", Some("posts_pkey")),
                ("columns", Some("id")),
                ("is_unique", Some("true")),
                ("is_primary", Some("true")),
                ("method", Some("btree")),
                ("has_expressions", Some("false")),
                ("is_partial", Some("false")),
                (
                    "definition",
                    Some("CREATE UNIQUE INDEX posts_pkey ON public.posts USING btree (id)"),
                ),
            ]),
            row(&[
                ("name", Some("posts_meta_index")),
                ("columns", Some("meta")),
                ("is_unique", Some("false")),
                ("is_primary", Some("false")),
                ("method", Some("gin")),
                ("has_expressions", Some("false")),
                ("is_partial", Some("false")),
                (
                    "definition",
                    Some("CREATE INDEX posts_meta_index ON public.posts USING gin (meta)"),
                ),
            ]),
            row(&[
                ("name", Some("posts_body_fulltext")),
                ("columns", Some("")),
                ("is_unique", Some("false")),
                ("is_primary", Some("false")),
                ("method", Some("gin")),
                ("has_expressions", Some("true")),
                ("is_partial", Some("false")),
                (
                    "definition",
                    Some(
                        "CREATE INDEX posts_body_fulltext ON public.posts USING gin (to_tsvector('english'::regconfig, body))",
                    ),
                ),
            ]),
        ];
        let foreign_keys = [row(&[
            ("name", Some("posts_author_id_foreign")),
            ("columns", Some("author_id")),
            ("foreign_schema", Some("public")),
            ("is_current", Some("true")),
            ("foreign_table", Some("users")),
            ("foreign_columns", Some("id")),
            ("on_update", Some("a")),
            ("on_delete", Some("n")),
        ])];
        let checks = [row(&[
            ("name", Some("posts_status_check")),
            (
                "definition",
                Some(
                    "CHECK (((status)::text = ANY ((ARRAY['draft'::character varying, 'live'::character varying])::text[])))",
                ),
            ),
        ])];

        let table = table("posts", &columns, &indexes, &foreign_keys, &checks).unwrap();
        let id = table.column("id").unwrap();
        assert!(id.auto_increment);
        assert_eq!(id.kind, ColumnType::Integer(IntegerSize::Big));
        assert_eq!(id.default, None);

        let status = table.column("status").unwrap();
        assert_eq!(status.kind, ColumnType::Enum(vec!["draft".into(), "live".into()]));
        assert_eq!(status.default, Some(DefaultValue::Text("draft".into())));
        assert_eq!(table.column("score").unwrap().default, Some(DefaultValue::Integer(0)));
        assert_eq!(
            table.column("meta").unwrap().default,
            Some(DefaultValue::Text("{}".into()))
        );
        let published_at = table.column("published_at").unwrap();
        assert_eq!(published_at.kind, ColumnType::Timestamp(Some(0)));
        assert_eq!(published_at.default, Some(DefaultValue::CurrentTimestamp));
        assert_eq!(table.column("tags").unwrap().kind, ColumnType::Raw("text[]".into()));

        assert_eq!(table.primary_key().unwrap().columns, ["id"]);
        let meta = table
            .indexes
            .iter()
            .find(|index| index.name == "posts_meta_index")
            .unwrap();
        assert_eq!(meta.algorithm.as_deref(), Some("gin"));
        assert_eq!(table.raw_statements.len(), 1);
        assert_eq!(table.foreign_keys[0].on_delete, ReferentialAction::SetNull);
        assert_eq!(table.foreign_keys[0].on_update, ReferentialAction::NoAction);
    }

    #[test]
    fn parses_defaults() {
        assert_eq!(parse_default("'it''s'::text"), Some(DefaultValue::Text("it's".into())));
        assert_eq!(parse_default("(-1)"), Some(DefaultValue::Integer(-1)));
        assert_eq!(parse_default("0.5::numeric"), Some(DefaultValue::Float("0.5".into())));
        assert_eq!(parse_default("true"), Some(DefaultValue::Boolean(true)));
        assert_eq!(parse_default("NULL::character varying"), None);
        assert_eq!(parse_default("CURRENT_TIMESTAMP"), Some(DefaultValue::CurrentTimestamp));
        assert_eq!(
            parse_default("timezone('UTC'::text, now())"),
            Some(DefaultValue::Expression("timezone('UTC'::text, now())".into()))
        );
        assert_eq!(
            parse_default("gen_random_uuid()"),
            Some(DefaultValue::Expression("gen_random_uuid()".into()))
        );
    }

    #[test]
    fn reads_enums_views_and_schemas() {
        assert_eq!(
            enum_values("kind", "CHECK ((kind = ANY (ARRAY['a'::text, 'b'::text])))").unwrap(),
            ["a", "b"]
        );
        assert_eq!(enum_values("other", "CHECK ((kind = ANY (ARRAY['a'::text])))"), None);
        assert_eq!(
            view("active_users", " SELECT users.id\n   FROM users;").definition,
            "CREATE VIEW \"active_users\" AS SELECT users.id\n   FROM users"
        );
        let row = row(&[
            ("name", Some("events")),
            ("schema", Some("analytics")),
            ("is_current", Some("false")),
        ]);
        assert_eq!(qualified(&row).unwrap(), "analytics.events");
    }
}
