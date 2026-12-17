pub(crate) mod database;
mod replace;

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use orq_core::config::{ValidationRegistry, load};
use orq_core::secrets::contains_secret;
use sha2::{Digest, Sha256};

use super::paths::{DataFiles, DataRoot, Overrides};

pub use replace::{has_pending_recovery, lock_shared, recover, replace};

const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
const NAMES: [&str; 3] = [PROVIDERS, POLICY, HISTORY];

type Sha = [u8; 32];

#[derive(Debug, thiserror::Error)]
pub enum PortableError {
    #[error("{0}")]
    Invalid(String),
    #[error("se ha detectado material sensible en {0}")]
    Unsafe(String),
    #[error("error de SQLite en los datos portátiles: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no se pudo completar la operación de datos: {0}")]
    Io(#[from] io::Error),
}

pub(crate) fn check_config(
    providers: &str,
    policy: &str,
    registry: &ValidationRegistry<'_>,
) -> Result<(), PortableError> {
    for (name, text) in [(PROVIDERS, providers), (POLICY, policy)] {
        if contains_secret(text) {
            return Err(PortableError::Unsafe(name.into()));
        }
    }
    load(providers, policy, registry)
        .map(drop)
        .map_err(|error| invalid(error.to_string()))
}

fn invalid(message: impl Into<String>) -> PortableError {
    PortableError::Invalid(message.into())
}

fn targets(root: &DataRoot) -> DataFiles {
    root.files(&Overrides::default())
}

fn paths(files: &DataFiles) -> [&Path; 3] {
    [&files.providers, &files.policy, &files.history]
}

fn sha256(path: &Path) -> io::Result<Sha> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize().into());
        }
        hasher.update(&buffer[..read]);
    }
}
