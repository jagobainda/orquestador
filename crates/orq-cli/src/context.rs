use std::fs;
use std::io::{self, Read};

use orq_core::config::ConfigError;
use orq_engine::commands::context::CommandContext;
use orq_engine::providers::REGISTRY;
use orq_engine::store::config::ConfigStoreError;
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
    CommandContext::load(&root, overrides, &REGISTRY).map_err(|error| match error {
        ConfigStoreError::Io { path, source }
            if source.kind() == io::ErrorKind::NotFound
                && [&cli.config, &cli.policy]
                    .into_iter()
                    .flatten()
                    .any(|explicit| *explicit == path) =>
        {
            ConfigStoreError::Invalid(ConfigError {
                errors: vec![format!("{}: no existe", path.display())],
            })
            .into()
        }
        error => error.into(),
    })
}

pub fn read_stdin(flag: &str) -> Result<String, CliError> {
    let mut text = String::new();
    io::stdin()
        .read_to_string(&mut text)
        .map(|_| text)
        .map_err(|error| read_error(flag, error))
}

pub fn read_json_argument(value: &str, flag: &str) -> Result<Value, CliError> {
    let text = if value == "-" {
        read_stdin(flag)?
    } else if value.trim_start().starts_with('{') {
        value.to_owned()
    } else {
        fs::read_to_string(value).map_err(|error| read_error(flag, error))?
    };
    serde_json::from_str(&text)
        .map_err(|error| CliError::runtime(format!("error: JSON no válido en {flag}: {error}")))
}

fn read_error(flag: &str, error: io::Error) -> CliError {
    CliError::runtime(format!("error: no se pudo leer {flag}: {error}"))
}
