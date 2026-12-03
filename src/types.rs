//! Map the type names that databases report to schema builder types.
//!
//! Each database names its types differently: PostgreSQL's `format_type` reports
//! `character varying(255)`, MySQL's `column_type` reports `int unsigned`, and SQLite keeps the
//! declared type as written. These functions turn such a name into a [`ColumnType`] and say
//! whether it is unsigned. A type that the schema builder has no method for becomes
//! [`ColumnType::Raw`].

use crate::model::{ColumnType, Driver, IntegerSize, TextSize};

/// A type name split into its base name, its parenthesized arguments, and what follows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeName {
    /// The lowercased name before the parentheses, such as `varchar` or `timestamp`.
    pub base: String,
    /// The arguments inside the parentheses, trimmed. Quoted enum values keep their quotes.
    pub args: Vec<String>,
    /// The lowercased words after the parentheses, such as `unsigned` or `without time zone`.
    pub suffix: String,
}

impl TypeName {
    /// Split a type name such as `decimal(8,2) unsigned` or `timestamp(0) without time zone`.
    #[must_use]
    pub fn parse(name: &str) -> Self {
        let name = name.trim();
        let Some(open) = name.find('(') else {
            let lower = name.to_ascii_lowercase();
            let mut words: Vec<&str> = lower.split_whitespace().collect();
            // MySQL's attributes follow the type, as in `bigint unsigned`.
            let attributes = words
                .iter()
                .rev()
                .take_while(|word| matches!(**word, "unsigned" | "signed" | "zerofill"))
                .count();
            let suffix = words.split_off(words.len() - attributes).join(" ");
            return Self {
                base: words.join(" "),
                args: Vec::new(),
                suffix,
            };
        };
        let close = matching_paren(name, open).unwrap_or(name.len());
        let inner = name.get(open + 1..close).unwrap_or_default();
        let rest = name.get(close + 1..).unwrap_or_default();
        Self {
            base: name[..open].trim().to_ascii_lowercase(),
            args: split_top_level(inner, ',')
                .into_iter()
                .map(|arg| arg.trim().to_owned())
                .filter(|arg| !arg.is_empty())
                .collect(),
            suffix: rest
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase(),
        }
    }

    fn number(&self, index: usize) -> Option<u32> {
        self.args.get(index).and_then(|arg| arg.parse().ok())
    }

    fn small(&self, index: usize) -> Option<u8> {
        self.args.get(index).and_then(|arg| arg.parse().ok())
    }
}

/// The index of the parenthesis that closes the one at `open`, skipping quoted text.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices().skip_while(|(index, _)| *index < open).peekable();
    while let Some((index, ch)) = chars.next() {
        match quote {
            Some(q) if ch == q => {
                // A doubled quote is an escaped quote.
                if chars.peek().is_some_and(|(_, next)| *next == q) {
                    chars.next();
                } else {
                    quote = None;
                }
            }
            Some(_) => {}
            None => match ch {
                '\'' | '"' | '`' => quote = Some(ch),
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

/// Split `text` on `separator` where it isn't inside parentheses or quotes.
#[must_use]
pub fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                current.push(ch);
                if ch == q {
                    if chars.peek() == Some(&q) {
                        current.push(q);
                        chars.next();
                    } else {
                        quote = None;
                    }
                }
            }
            None => match ch {
                '\'' | '"' | '`' => {
                    quote = Some(ch);
                    current.push(ch);
                }
                '[' => {
                    quote = Some(']');
                    current.push(ch);
                }
                '(' => {
                    depth += 1;
                    current.push(ch);
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    current.push(ch);
                }
                ch if ch == separator && depth == 0 => parts.push(std::mem::take(&mut current)),
                ch => current.push(ch),
            },
        }
    }
    parts.push(current);
    parts
}

/// Unquote a SQL string literal such as `'it''s'`. Returns `None` for text that isn't one.
#[must_use]
pub fn unquote_literal(text: &str) -> Option<String> {
    let inner = text.trim().strip_prefix('\'')?.strip_suffix('\'')?;
    let mut value = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\'' {
            // Only a doubled quote may appear inside the literal.
            if chars.next() != Some('\'') {
                return None;
            }
        }
        value.push(ch);
    }
    Some(value)
}

/// The values of an `enum('a','b')` or `set('a','b')` type, or of an `in ('a', 'b')` list.
#[must_use]
pub fn literal_list(args: &[String]) -> Option<Vec<String>> {
    args.iter().map(|arg| unquote_literal(arg)).collect()
}

/// Map a type name reported by `driver` to a schema builder type, and whether it is unsigned.
#[must_use]
pub fn map_type(driver: Driver, type_name: &str) -> (ColumnType, bool) {
    let parsed = TypeName::parse(type_name);
    match driver {
        Driver::Sqlite => (sqlite(&parsed, type_name), false),
        Driver::MySql | Driver::MariaDb => {
            let unsigned = parsed.suffix.split_whitespace().any(|word| word == "unsigned");
            (mysql(&parsed, type_name), unsigned)
        }
        Driver::Postgres => (postgres(&parsed, type_name), false),
    }
}

fn raw(type_name: &str) -> ColumnType {
    ColumnType::Raw(type_name.trim().to_owned())
}

fn sqlite(parsed: &TypeName, type_name: &str) -> ColumnType {
    let base = parsed.base.as_str();
    match base {
        "tinyint" if parsed.number(0) == Some(1) => ColumnType::Boolean,
        "boolean" | "bool" => ColumnType::Boolean,
        "integer" | "int" => ColumnType::Integer(IntegerSize::Integer),
        "bigint" => ColumnType::Integer(IntegerSize::Big),
        "mediumint" => ColumnType::Integer(IntegerSize::Medium),
        "smallint" => ColumnType::Integer(IntegerSize::Small),
        "tinyint" => ColumnType::Integer(IntegerSize::Tiny),
        "varchar" | "nvarchar" | "varchar2" | "character varying" | "string" => {
            ColumnType::String(parsed.number(0).unwrap_or(255))
        }
        "char" | "character" | "nchar" => ColumnType::Char(parsed.number(0).unwrap_or(255)),
        "text" | "clob" => ColumnType::Text(TextSize::Text),
        "tinytext" => ColumnType::Text(TextSize::Tiny),
        "mediumtext" => ColumnType::Text(TextSize::Medium),
        "longtext" => ColumnType::Text(TextSize::Long),
        "json" => ColumnType::Json,
        "jsonb" => ColumnType::Jsonb,
        "date" => ColumnType::Date,
        // The framework writes both `date_time` and `timestamp` as `datetime` on SQLite.
        "datetime" | "timestamp" => ColumnType::Timestamp(None),
        "time" => ColumnType::Time {
            precision: None,
            time_zone: false,
        },
        "float" => ColumnType::Float(53),
        "double" | "double precision" | "real" => ColumnType::Double,
        "decimal" | "numeric" => ColumnType::Decimal {
            total: parsed.small(0).unwrap_or(8),
            places: parsed.small(1).unwrap_or(2),
        },
        "blob" | "" => ColumnType::Binary {
            length: None,
            fixed: false,
        },
        "uuid" => ColumnType::Uuid,
        "year" => ColumnType::Year,
        "geometry" => ColumnType::Geometry,
        _ => raw(type_name),
    }
}

fn mysql(parsed: &TypeName, type_name: &str) -> ColumnType {
    let base = parsed.base.as_str();
    match base {
        "tinyint" if parsed.number(0) == Some(1) => ColumnType::Boolean,
        "bit" if parsed.number(0).unwrap_or(1) == 1 => ColumnType::Boolean,
        "bool" | "boolean" => ColumnType::Boolean,
        "tinyint" => ColumnType::Integer(IntegerSize::Tiny),
        "smallint" => ColumnType::Integer(IntegerSize::Small),
        "mediumint" => ColumnType::Integer(IntegerSize::Medium),
        "int" | "integer" => ColumnType::Integer(IntegerSize::Integer),
        "bigint" => ColumnType::Integer(IntegerSize::Big),
        "varchar" => ColumnType::String(parsed.number(0).unwrap_or(255)),
        "char" => ColumnType::Char(parsed.number(0).unwrap_or(1)),
        "tinytext" => ColumnType::Text(TextSize::Tiny),
        "text" => ColumnType::Text(TextSize::Text),
        "mediumtext" => ColumnType::Text(TextSize::Medium),
        "longtext" => ColumnType::Text(TextSize::Long),
        // MySQL stores `float(p)` with p up to 24 as `float` and above as `double`.
        "float" => ColumnType::Float(24),
        "double" | "double precision" | "real" => ColumnType::Double,
        "decimal" | "numeric" => match (parsed.small(0), parsed.small(1)) {
            (Some(total), places) => ColumnType::Decimal {
                total,
                places: places.unwrap_or(0),
            },
            (None, _) => ColumnType::Decimal { total: 10, places: 0 },
        },
        "enum" => literal_list(&parsed.args).map_or_else(|| raw(type_name), ColumnType::Enum),
        "set" => literal_list(&parsed.args).map_or_else(|| raw(type_name), ColumnType::Set),
        "json" => ColumnType::Json,
        "date" => ColumnType::Date,
        "datetime" => ColumnType::DateTime(Some(parsed.small(0).unwrap_or(0))),
        // The framework's `timestamp` is `datetime` on MySQL, so a MySQL `timestamp` maps to it and
        // the report says so.
        "timestamp" => ColumnType::Timestamp(Some(parsed.small(0).unwrap_or(0))),
        "time" => ColumnType::Time {
            precision: Some(parsed.small(0).unwrap_or(0)),
            time_zone: false,
        },
        "year" => ColumnType::Year,
        "blob" => ColumnType::Binary {
            length: None,
            fixed: false,
        },
        "varbinary" => ColumnType::Binary {
            length: parsed.number(0),
            fixed: false,
        },
        "binary" => ColumnType::Binary {
            length: Some(parsed.number(0).unwrap_or(1)),
            fixed: true,
        },
        "uuid" => ColumnType::Uuid,
        "geometry" => ColumnType::Geometry,
        "vector" => parsed.number(0).map_or_else(|| raw(type_name), ColumnType::Vector),
        _ => raw(type_name),
    }
}

fn postgres(parsed: &TypeName, type_name: &str) -> ColumnType {
    if type_name.trim_end().ends_with("[]") {
        return raw(type_name);
    }
    let with_time_zone = parsed.suffix == "with time zone" || parsed.base.ends_with("with time zone");
    let base = parsed
        .base
        .trim_end_matches(" without time zone")
        .trim_end_matches(" with time zone");
    match base {
        "smallint" | "int2" => ColumnType::Integer(IntegerSize::Small),
        "integer" | "int" | "int4" => ColumnType::Integer(IntegerSize::Integer),
        "bigint" | "int8" => ColumnType::Integer(IntegerSize::Big),
        "boolean" | "bool" => ColumnType::Boolean,
        "character varying" | "varchar" => match parsed.number(0) {
            Some(length) => ColumnType::String(length),
            None => raw(type_name),
        },
        "character" | "char" | "bpchar" => ColumnType::Char(parsed.number(0).unwrap_or(1)),
        "text" => ColumnType::Text(TextSize::Text),
        "real" | "float4" => ColumnType::Float(24),
        "double precision" | "float8" => ColumnType::Double,
        "numeric" | "decimal" => match (parsed.small(0), parsed.small(1)) {
            (Some(total), places) => ColumnType::Decimal {
                total,
                places: places.unwrap_or(0),
            },
            (None, _) => raw(type_name),
        },
        "json" => ColumnType::Json,
        "jsonb" => ColumnType::Jsonb,
        "date" => ColumnType::Date,
        "timestamp" if with_time_zone => raw(type_name),
        "timestamp" => ColumnType::Timestamp(Some(parsed.small(0).unwrap_or(6))),
        "time" => ColumnType::Time {
            precision: Some(parsed.small(0).unwrap_or(6)),
            time_zone: with_time_zone,
        },
        "bytea" => ColumnType::Binary {
            length: None,
            fixed: false,
        },
        "uuid" => ColumnType::Uuid,
        "geometry" if parsed.args.is_empty() => ColumnType::Geometry,
        "geography" if parsed.args.is_empty() || is_default_geography(&parsed.args) => ColumnType::Geography,
        "vector" => parsed.number(0).map_or_else(|| raw(type_name), ColumnType::Vector),
        _ => raw(type_name),
    }
}

/// Whether the arguments are those of the framework's `geography(geometry, 4326)`.
fn is_default_geography(args: &[String]) -> bool {
    matches!(args, [kind, srid] if kind.eq_ignore_ascii_case("geometry") && srid == "4326")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_type_names() {
        let parsed = TypeName::parse("decimal(8, 2) unsigned zerofill");
        assert_eq!(parsed.base, "decimal");
        assert_eq!(parsed.args, ["8", "2"]);
        assert_eq!(parsed.suffix, "unsigned zerofill");

        let parsed = TypeName::parse("timestamp(3) without time zone");
        assert_eq!(parsed.base, "timestamp");
        assert_eq!(parsed.suffix, "without time zone");

        let parsed = TypeName::parse("enum('a,b','it''s')");
        assert_eq!(parsed.args, ["'a,b'", "'it''s'"]);
        assert_eq!(literal_list(&parsed.args).unwrap(), ["a,b", "it's"]);
    }

    #[test]
    fn maps_mysql_types() {
        use ColumnType as T;
        let map = |name| map_type(Driver::MySql, name);
        assert_eq!(map("bigint unsigned"), (T::Integer(IntegerSize::Big), true));
        assert_eq!(map("int"), (T::Integer(IntegerSize::Integer), false));
        assert_eq!(map("tinyint(1)"), (T::Boolean, false));
        assert_eq!(map("varchar(100)").0, T::String(100));
        assert_eq!(map("decimal(10,4)").0, T::Decimal { total: 10, places: 4 });
        assert_eq!(
            map("enum('draft','published')").0,
            T::Enum(vec!["draft".into(), "published".into()])
        );
        assert_eq!(map("datetime(3)").0, T::DateTime(Some(3)));
        assert_eq!(map("timestamp").0, T::Timestamp(Some(0)));
        assert_eq!(
            map("varbinary(16)").0,
            T::Binary {
                length: Some(16),
                fixed: false
            }
        );
        assert_eq!(
            map("binary(16)").0,
            T::Binary {
                length: Some(16),
                fixed: true
            }
        );
        assert_eq!(map("float").0, T::Float(24));
        assert_eq!(map("point").0, T::Raw("point".into()));
        assert_eq!(map("longblob").0, T::Raw("longblob".into()));
    }

    #[test]
    fn maps_postgres_types() {
        use ColumnType as T;
        let map = |name| map_type(Driver::Postgres, name).0;
        assert_eq!(map("character varying(255)"), T::String(255));
        assert_eq!(map("character varying"), T::Raw("character varying".into()));
        assert_eq!(map("character(2)"), T::Char(2));
        assert_eq!(map("timestamp(0) without time zone"), T::Timestamp(Some(0)));
        assert_eq!(map("timestamp without time zone"), T::Timestamp(Some(6)));
        assert_eq!(
            map("timestamp with time zone"),
            T::Raw("timestamp with time zone".into())
        );
        assert_eq!(
            map("time(3) with time zone"),
            T::Time {
                precision: Some(3),
                time_zone: true
            }
        );
        assert_eq!(map("numeric(8,2)"), T::Decimal { total: 8, places: 2 });
        assert_eq!(map("double precision"), T::Double);
        assert_eq!(map("integer[]"), T::Raw("integer[]".into()));
        assert_eq!(map("geography(Geometry,4326)"), T::Geography);
        assert_eq!(map("geometry(Point,4326)"), T::Raw("geometry(Point,4326)".into()));
        assert_eq!(map("vector(3)"), T::Vector(3));
        assert_eq!(map("inet"), T::Raw("inet".into()));
    }

    #[test]
    fn maps_sqlite_types() {
        use ColumnType as T;
        let map = |name| map_type(Driver::Sqlite, name).0;
        assert_eq!(map("varchar"), T::String(255));
        assert_eq!(map("VARCHAR(40)"), T::String(40));
        assert_eq!(map("tinyint(1)"), T::Boolean);
        assert_eq!(map("datetime"), T::Timestamp(None));
        assert_eq!(map("numeric"), T::Decimal { total: 8, places: 2 });
        assert_eq!(map("money"), T::Raw("money".into()));
    }
}
