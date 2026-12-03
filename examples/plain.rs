//! Generate migrations for a schema built by hand, without a database or the framework.
//!
//! ```shell
//! cargo run --example plain --no-default-features
//! ```

use laravel_migration_generator::{
    Column, ColumnType, DefaultValue, Driver, ForeignKey, Generator, GeneratorOptions, Index, IndexKind, IntegerSize,
    ReferentialAction, Schema, Table,
};

fn main() -> laravel_migration_generator::Result<()> {
    let mut users = Table::new("users");
    users.columns = vec![
        Column::new("id", ColumnType::Integer(IntegerSize::Big))
            .unsigned()
            .auto_increment(),
        Column::new("name", ColumnType::String(255)).comment("Display name"),
        Column::new("email", ColumnType::String(255)),
        Column::new("active", ColumnType::Boolean).default(DefaultValue::Boolean(true)),
        Column::new("created_at", ColumnType::Timestamp(Some(0))).nullable(),
        Column::new("updated_at", ColumnType::Timestamp(Some(0))).nullable(),
    ];
    users.indexes = vec![Index::new("users_email_unique", IndexKind::Unique, &["email"])];

    let mut posts = Table::new("posts");
    posts.columns = vec![
        Column::new("id", ColumnType::Integer(IntegerSize::Big))
            .unsigned()
            .auto_increment(),
        Column::new("user_id", ColumnType::Integer(IntegerSize::Big)).unsigned(),
        Column::new("title", ColumnType::String(200)),
    ];
    let mut author = ForeignKey::new(&["user_id"], "users", &["id"]);
    author.name = Some("posts_user_id_foreign".into());
    author.on_delete = ReferentialAction::Cascade;
    posts.foreign_keys.push(author);

    let mut schema = Schema::new(Driver::MySql);
    schema.tables = vec![posts, users];

    let options = GeneratorOptions::new(jiff::civil::date(2026, 12, 2).at(10, 0, 0, 0));
    let generation = Generator::new(options).generate(&schema)?;
    for file in &generation.files {
        println!("// {}\n{}", file.filename, file.contents);
    }
    Ok(())
}
