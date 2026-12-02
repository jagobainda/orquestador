use std::fs;
use std::io::{self, Read};

use orq_engine::commands::context::CommandContext;
use orq_engine::providers::REGISTRY;
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv};
use serde_json::Value;

use crate::args::Cli;
use crate::error::CliError;

pub fn load_context(cli: &Cli) -> Result<CommandContext, CliError> {
    let root = DataRoot::resolve(&PathEnv::current())?;
    let missing_default = [
        (cli.config.is_none(), root.providers()),
        (cli.policy.is_none(), root.policy()),
    ]
    .into_iter()
    .any(|(default, path)| default && !path.exists());
    if missing_default {
        return Err(CliError::runtime(format!(
            "error: no hay configuración en {}; impórtala con 'orq migrar --desde <carpeta de la skill>' o abre la aplicación",
            root.path().display()
        )));
    }
    let overrides = Overrides {
        config: cli.config.as_deref(),
        policy: cli.policy.as_deref(),
        db: cli.db.as_deref(),
    };
    Ok(CommandContext::load(&root, overrides, &REGISTRY)?)
}

pub fn read_json_argument(value: &str, flag: &str) -> Result<Value, CliError> {
    let text = if value == "-" {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).map(|_| text)
    } else if value.trim_start().starts_with('{') {
        Ok(value.to_owned())
    } else {
        fs::read_to_string(value)
    }
    .map_err(|error| CliError::runtime(format!("error: no se pudo leer {flag}: {error}")))?;
    serde_json::from_str(&text)
        .map_err(|error| CliError::runtime(format!("error: JSON no válido en {flag}: {error}")))
}
