mod archive;
pub(crate) mod database;
mod replace;

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use chrono::{DateTime, SecondsFormat, Utc};
use orq_core::config::{ValidationRegistry, load};
use orq_core::secrets::contains_secret;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::config::{self, ConfigStoreError, Revision};
use super::legacy::{History, HistoryError, SCHEMA_VERSION};
use super::paths::{DataFiles, DataRoot, ExclusiveLock, Overrides, SharedLock};

pub use replace::{lock_shared, recover, replace};

pub const FORMAT_VERSION: u32 = 1;
pub const ARCHIVE_LIMIT: u64 = 100 * 1024 * 1024;
pub const EXPANDED_LIMIT: u64 = 256 * 1024 * 1024;

const MANIFEST: &str = "manifest.json";
const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
const NAMES: [&str; 3] = [PROVIDERS, POLICY, HISTORY];

type Sha = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format_version: u32,
    pub app_version: String,
    pub exported_at: String,
    pub sqlite_user_version: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum PortableError {
    #[error("{0}")]
    Invalid(String),
    #[error("se ha detectado material sensible en {0}")]
    Unsafe(String),
    #[error("La importación ya no coincide con los datos actuales.")]
    Stale,
    #[error(transparent)]
    Config(#[from] ConfigStoreError),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error("error de SQLite en los datos portátiles: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no se pudo completar la operación de datos: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug)]
pub struct StagedImport {
    staging: TempDir,
    manifest: Manifest,
    digests: [Sha; 3],
    base: Base,
    will_replace: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Base {
    config: Option<Revision>,
    history: Option<Sha>,
}

impl StagedImport {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn will_replace(&self) -> bool {
        self.will_replace
    }

    fn files(&self) -> DataFiles {
        staged_files(self.staging.path())
    }
}

pub fn export(
    lock: &ExclusiveLock,
    root: &DataRoot,
    registry: &ValidationRegistry<'_>,
) -> Result<Vec<u8>, PortableError> {
    recover(lock, root)?;
    let document = config::read(&targets(root))?;
    check_config(&document.providers, &document.policy, registry)?;
    let staging = TempDir::new()?;
    let snapshot = staging.path().join(HISTORY);
    if root.history().exists() {
        database::snapshot(&root.history(), &snapshot)?;
    } else {
        drop(History::open(&snapshot)?);
    }
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").into(),
        exported_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        sqlite_user_version: database::inspect(&snapshot)?,
    };
    archive::write(&manifest, &document.providers, &document.policy, &snapshot)
}

pub fn stage_import(
    _lock: &SharedLock,
    root: &DataRoot,
    archive: &[u8],
    registry: &ValidationRegistry<'_>,
) -> Result<StagedImport, PortableError> {
    let staging = TempDir::new()?;
    archive::extract(archive, staging.path())?;
    let manifest = read_manifest(&staging.path().join(MANIFEST))?;
    let files = staged_files(staging.path());
    check_config(
        &read_text(&files.providers, PROVIDERS)?,
        &read_text(&files.policy, POLICY)?,
        registry,
    )?;
    let version = database::inspect(&files.history)?;
    if version != manifest.sqlite_user_version {
        return Err(invalid(format!(
            "{MANIFEST} declara el esquema {} pero {HISTORY} tiene el esquema {version}",
            manifest.sqlite_user_version
        )));
    }
    if version < SCHEMA_VERSION {
        drop(History::open(&files.history)?);
    }
    let digests = digests(&files)?;
    let targets = targets(root);
    Ok(StagedImport {
        manifest,
        digests,
        base: current_base(root)?,
        will_replace: paths(&targets).iter().any(|path| path.exists()),
        staging,
    })
}

pub fn commit_import(
    lock: &ExclusiveLock,
    root: &DataRoot,
    staged: StagedImport,
) -> Result<PathBuf, PortableError> {
    recover(lock, root)?;
    if current_base(root)? != staged.base {
        return Err(PortableError::Stale);
    }
    replace::replace_files(root, &staged.files(), Some(&staged.digests))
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

fn read_manifest(path: &Path) -> Result<Manifest, PortableError> {
    let manifest: Manifest = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| invalid(format!("{MANIFEST} no válido: {error}")))?;
    if manifest.format_version != FORMAT_VERSION {
        return Err(invalid(format!(
            "versión de formato {} no admitida; se admite la {FORMAT_VERSION}",
            manifest.format_version
        )));
    }
    DateTime::parse_from_rfc3339(&manifest.exported_at)
        .map_err(|_| invalid(format!("{MANIFEST}: exported_at no es una fecha RFC 3339")))?;
    Ok(manifest)
}

fn read_text(path: &Path, name: &str) -> Result<String, PortableError> {
    String::from_utf8(fs::read(path)?).map_err(|_| invalid(format!("{name} no está en UTF-8")))
}

fn current_base(root: &DataRoot) -> Result<Base, PortableError> {
    let config = match config::read(&targets(root)) {
        Ok(document) => Some(document.revision),
        Err(ConfigStoreError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            None
        }
        Err(error) => return Err(error.into()),
    };
    let history = root.history();
    Ok(Base {
        config,
        history: history
            .exists()
            .then(|| database::digest(&history))
            .transpose()?,
    })
}

fn targets(root: &DataRoot) -> DataFiles {
    root.files(&Overrides::default())
}

fn staged_files(dir: &Path) -> DataFiles {
    DataFiles {
        providers: dir.join(PROVIDERS),
        policy: dir.join(POLICY),
        history: dir.join(HISTORY),
    }
}

fn paths(files: &DataFiles) -> [&Path; 3] {
    [&files.providers, &files.policy, &files.history]
}

fn digests(files: &DataFiles) -> io::Result<[Sha; 3]> {
    let [providers, policy, history] = paths(files);
    Ok([sha256(providers)?, sha256(policy)?, sha256(history)?])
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
