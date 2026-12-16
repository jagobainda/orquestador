use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use orq_core::config::{
    ConfigError, LookupError, ValidationRegistry, load_values, parse_document,
    validate_configuration, validate_provider_toggle,
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::paths::{DataFiles, ExclusiveLock};

pub const DEFAULT_PROVIDERS: &str = include_str!("../../../defaults/proveedores.json");
pub const DEFAULT_POLICY: &str = include_str!("../../../defaults/politica.json");

const INSTALL_INTENT: &str = "defaults.pending";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision(String);

impl Revision {
    fn of(providers: &[u8], policy: &[u8]) -> Self {
        let digest = Sha256::new()
            .chain_update(providers.len().to_le_bytes())
            .chain_update(providers)
            .chain_update(policy)
            .finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
        }
        Self(hex)
    }

    pub fn etag(&self) -> String {
        format!("\"{}\"", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDocument {
    pub providers: String,
    pub policy: String,
    pub revision: Revision,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToggleOutcome {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "habilitado")]
    pub enabled: bool,
    #[serde(rename = "estado_verificacion")]
    pub verification_state: Value,
    #[serde(skip)]
    pub revision: Revision,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigStoreError {
    #[error("La configuración ha cambiado.")]
    Conflict,
    #[error(transparent)]
    UnknownProvider(#[from] LookupError),
    #[error("{0}")]
    Unverified(String),
    #[error(transparent)]
    Invalid(#[from] ConfigError),
    #[error("no se pudo acceder a {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

pub fn read(files: &DataFiles) -> Result<ConfigDocument, ConfigStoreError> {
    let (providers, policy) = read_pair(files)?;
    let revision = Revision::of(&providers, &policy);
    Ok(ConfigDocument {
        providers: utf8(providers, &files.providers)?,
        policy: utf8(policy, &files.policy)?,
        revision,
    })
}

pub fn set_provider_enabled(
    _lock: &ExclusiveLock,
    files: &DataFiles,
    expected: &Revision,
    provider_id: &str,
    enabled: bool,
    registry: &ValidationRegistry<'_>,
) -> Result<ToggleOutcome, ConfigStoreError> {
    let current = read(files)?;
    if current.revision != *expected {
        return Err(ConfigStoreError::Conflict);
    }
    let mut providers = parse_document(&current.providers, "proveedores.json")?;
    let policy = parse_document(&current.policy, "politica.json")?;
    if !providers.is_object() {
        let errors = validate_configuration(&providers, &policy, registry);
        return Err(ConfigError { errors }.into());
    }
    let provider = providers["proveedores"]
        .as_array_mut()
        .and_then(|list| list.iter_mut().find(|item| item["id"] == provider_id))
        .ok_or_else(|| LookupError(format!("proveedor desconocido: {provider_id}")))?;
    let verification_state = provider["estado_verificacion"].clone();
    validate_provider_toggle(
        provider_id,
        verification_state.as_str().unwrap_or_default(),
        enabled,
    )
    .map_err(ConfigStoreError::Unverified)?;
    let unchanged = provider["habilitado"] == enabled;
    provider["habilitado"] = Value::Bool(enabled);
    load_values(providers.clone(), policy, registry)?;

    let revision = if unchanged {
        current.revision
    } else {
        let text = render_like(&providers, &current.providers);
        write_atomic(&files.providers, text.as_bytes()).map_err(io_error(&files.providers))?;
        Revision::of(text.as_bytes(), current.policy.as_bytes())
    };
    Ok(ToggleOutcome {
        provider: provider_id.to_owned(),
        enabled,
        verification_state,
        revision,
    })
}

pub fn install_defaults(files: &DataFiles) -> Result<bool, ConfigStoreError> {
    let intent = files.providers.with_file_name(INSTALL_INTENT);
    if !intent.exists() {
        if files.providers.exists() || files.policy.exists() {
            return Ok(false);
        }
        write_atomic(&intent, b"").map_err(io_error(&intent))?;
    }
    let missing: Vec<_> = [
        (&files.providers, DEFAULT_PROVIDERS),
        (&files.policy, DEFAULT_POLICY),
    ]
    .into_iter()
    .filter(|(path, _)| !path.exists())
    .map(|(path, text)| staged(path, text.as_bytes()).map_err(io_error(path)))
    .collect::<Result<_, _>>()?;
    for (file, target) in missing {
        file.persist_noclobber(&target)
            .map_err(|error| io_error(&target)(error.error))?;
    }
    fs::remove_file(&intent).map_err(io_error(&intent))?;
    Ok(true)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (file, target) = staged(path, bytes)?;
    file.persist(target).map(drop).map_err(|error| error.error)
}

fn staged(path: &Path, bytes: &[u8]) -> io::Result<(NamedTempFile, PathBuf)> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let dir = dir.canonicalize()?;
    let mut file = NamedTempFile::new_in(&dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok((file, dir.join(name)))
}

fn render_like(value: &Value, original: &str) -> String {
    let mut text = serde_json::to_string_pretty(value).expect("JSON value serializes");
    if original.ends_with('\n') {
        text.push('\n');
    }
    if original.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    text
}

fn read_pair(files: &DataFiles) -> Result<(Vec<u8>, Vec<u8>), ConfigStoreError> {
    let read = |path: &Path| fs::read(path).map_err(io_error(path));
    Ok((read(&files.providers)?, read(&files.policy)?))
}

fn utf8(bytes: Vec<u8>, path: &Path) -> Result<String, ConfigStoreError> {
    String::from_utf8(bytes)
        .map_err(|error| io_error(path)(io::Error::new(io::ErrorKind::InvalidData, error)))
}

fn io_error(path: &Path) -> impl Fn(io::Error) -> ConfigStoreError + '_ {
    move |source| ConfigStoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}
