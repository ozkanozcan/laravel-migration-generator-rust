use ::laravel::config::Section;

use crate::options::FilenamePatterns;

/// The `migration_generator` configuration section, read from the environment. It holds the
/// defaults of `migrate:generate`, which its options override (`config/migrations-generator.php`
/// in the PHP package).
///
/// Override single fields in `src/app.rs` with
/// `config.section_mut::<MigrationGeneratorConfig>().path = "database/generated".into()`.
#[derive(Clone, Debug, Section)]
pub struct MigrationGeneratorConfig {
    /// Where migrations are written, relative to the application's base path
    /// (`migration_target_path`).
    #[env("MIGRATION_GENERATOR_PATH", default = "database/migrations")]
    pub path: String,
    /// Filename pattern of table migrations (`filename_pattern.table`).
    #[env("MIGRATION_GENERATOR_TABLE_FILENAME", default = "[datetime]_create_[name]_table.rs")]
    pub table_filename: String,
    /// Filename pattern of view migrations (`filename_pattern.view`).
    #[env("MIGRATION_GENERATOR_VIEW_FILENAME", default = "[datetime]_create_[name]_view.rs")]
    pub view_filename: String,
    /// Filename pattern of stored procedure migrations (`filename_pattern.procedure`).
    #[env("MIGRATION_GENERATOR_PROC_FILENAME", default = "[datetime]_create_[name]_proc.rs")]
    pub procedure_filename: String,
    /// Filename pattern of foreign key migrations (`filename_pattern.foreign_key`).
    #[env(
        "MIGRATION_GENERATOR_FK_FILENAME",
        default = "[datetime]_add_foreign_keys_to_[name]_table.rs"
    )]
    pub foreign_key_filename: String,
    /// A migration template file with `{{ use }}` and `{{ up }}` placeholders
    /// (`migration_template_path`). The built-in template is used when unset.
    #[env("MIGRATION_GENERATOR_TEMPLATE_PATH")]
    pub template_path: Option<String>,
}

impl MigrationGeneratorConfig {
    /// The filename patterns of this section.
    #[must_use]
    pub fn patterns(&self) -> FilenamePatterns {
        FilenamePatterns {
            table: self.table_filename.clone(),
            view: self.view_filename.clone(),
            procedure: self.procedure_filename.clone(),
            foreign_key: self.foreign_key_filename.clone(),
        }
    }
}
