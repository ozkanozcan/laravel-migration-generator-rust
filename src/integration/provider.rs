use ::laravel::config::{Config, Env};
use ::laravel::container::Registrar;
use ::laravel::foundation::ServiceProvider;

/// Registers the `migration_generator` config section and the `migrate:generate` command.
///
/// ```ignore
/// Application::configure().with_providers(|providers| {
///     providers.add(laravel_migration_generator::MigrationGeneratorServiceProvider);
/// })
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct MigrationGeneratorServiceProvider;

impl ServiceProvider for MigrationGeneratorServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }
}
