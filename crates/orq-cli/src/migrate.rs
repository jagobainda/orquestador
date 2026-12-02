use orq_engine::providers::REGISTRY;
use orq_engine::store::migrate::{MigrateError, Sources, import_legacy};
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_engine::store::portable::PortableError;
use serde_json::json;

use crate::args::{Cli, MigrateArgs};
use crate::error::CliError;
use crate::output::print_json;

pub fn run(cli: &Cli, args: &MigrateArgs) -> Result<(), CliError> {
    if cli.config.is_some() || cli.policy.is_some() || cli.db.is_some() {
        return Err(CliError::rejected(
            "error: migrar no admite --config, --politica ni --db",
        ));
    }
    let root = DataRoot::resolve(&PathEnv::current())?;
    let sources = Sources::locate(&args.from, args.history.as_deref()).map_err(cli_error)?;
    let lock = root.lock_exclusive().map_err(|error| {
        CliError::runtime(format!(
            "error: no se pudo bloquear {}: {error}",
            root.data_lock().display()
        ))
    })?;
    let migration = import_legacy(
        &lock,
        &root,
        &sources,
        args.overwrite,
        &REGISTRY.validation(),
    )
    .map_err(cli_error)?;
    print_json(&json!({
        "ok": true,
        "cambiado": migration.changed,
        "avisos": migration.warnings,
    }))
}

fn cli_error(error: MigrateError) -> CliError {
    match error {
        MigrateError::History(error) => error.into(),
        MigrateError::Portable(PortableError::Invalid(_) | PortableError::Unsafe(_)) => {
            CliError::rejected(format!("error: {error}"))
        }
        error => CliError::runtime(format!("error: {error}")),
    }
}
