mod history;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::iter;
use std::path::{Path, PathBuf};

use orq_core::config::ValidationRegistry;
use serde_json::Value;
use tempfile::TempDir;

use super::legacy::{History, HistoryError, SCHEMA_VERSION};
use super::paths::{DataFiles, DataRoot, ExclusiveLock, LEGACY_HISTORY_ENV, Overrides, PathEnv};
use super::portable::{self, PortableError};

const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
const CLONE_HOMES: [&str; 2] = [".claude", ".agents"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sources {
    pub skill: PathBuf,
    pub clones: Vec<PathBuf>,
    pub history: PathBuf,
}

impl Sources {
    pub fn locate(skill: &Path, history: Option<&Path>) -> Result<Self, MigrateError> {
        let env = PathEnv {
            legacy_history: env::var_os(LEGACY_HISTORY_ENV),
            local_data: env_dir("LOCALAPPDATA").or_else(dirs::data_local_dir),
            ..PathEnv::default()
        };
        let clones = env_dir("USERPROFILE")
            .or_else(dirs::home_dir)
            .map(|home| {
                CLONE_HOMES
                    .iter()
                    .map(|dir| home.join(dir).join("skills").join("orquestador"))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            skill: skill.to_path_buf(),
            clones,
            history: env
                .legacy_history_source(history)
                .ok_or(MigrateError::NoHistorySource)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migration {
    pub changed: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error(
        "las copias de la skill no coinciden: {} y {}; unifícalas antes de migrar",
        first.display(),
        second.display()
    )]
    Diverged { first: PathBuf, second: PathBuf },
    #[error(
        "{} ya tiene datos distintos; repite con --sobrescribir para reemplazarlos tras guardar una copia",
        .0.display()
    )]
    Existing(PathBuf),
    #[error("no se encuentra el histórico de origen; indícalo con --historico")]
    NoHistorySource,
    #[error("no se puede copiar con seguridad el histórico {}: {reason}", path.display())]
    Snapshot { path: PathBuf, reason: String },
    #[error("no se pudo leer {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error(transparent)]
    Portable(#[from] PortableError),
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error("error de SQLite al comparar el histórico: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no se pudo preparar la migración: {0}")]
    Io(#[from] io::Error),
}

pub fn import_legacy(
    lock: &ExclusiveLock,
    root: &DataRoot,
    sources: &Sources,
    overwrite: bool,
    registry: &ValidationRegistry<'_>,
) -> Result<Migration, MigrateError> {
    portable::recover(lock, root)?;
    let providers = read_text(&sources.skill.join(PROVIDERS))?;
    let policy = read_text(&sources.skill.join(POLICY))?;
    portable::check_config(&providers, &policy, registry)?;
    check_clones(sources)?;
    let mut warnings = skill_databases(sources);

    let staging = TempDir::new()?;
    let staged = DataFiles {
        providers: staging.path().join(PROVIDERS),
        policy: staging.path().join(POLICY),
        history: staging.path().join(HISTORY),
    };
    fs::write(&staged.providers, providers)?;
    fs::write(&staged.policy, policy)?;
    let version = history::stage(&sources.history, staging.path(), &staged.history)?;
    if version < SCHEMA_VERSION {
        drop(History::open(&staged.history)?);
        warnings.push(format!(
            "histórico migrado del esquema {version} al {SCHEMA_VERSION}"
        ));
    }

    let targets = root.files(&Overrides::default());
    if same_data(&targets, &staged)? {
        return Ok(Migration {
            changed: false,
            warnings,
        });
    }
    let existing = [&targets.providers, &targets.policy, &targets.history]
        .iter()
        .any(|path| path.exists());
    if existing && !overwrite {
        return Err(MigrateError::Existing(root.path().to_path_buf()));
    }
    let backup = portable::replace(lock, root, &staged)?;
    if existing {
        warnings.push(format!(
            "datos anteriores guardados en {}",
            backup.display()
        ));
    }
    Ok(Migration {
        changed: true,
        warnings,
    })
}

fn read_text(path: &Path) -> Result<String, MigrateError> {
    fs::read(path)
        .and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        })
        .map_err(|source| MigrateError::Read {
            path: path.to_path_buf(),
            source,
        })
}

fn check_clones(sources: &Sources) -> Result<(), MigrateError> {
    for name in [PROVIDERS, POLICY] {
        let source = sources.skill.join(name);
        let present: Vec<PathBuf> = sources
            .clones
            .iter()
            .map(|clone| clone.join(name))
            .filter(|path| path.exists())
            .collect();
        let pairs = present
            .windows(2)
            .map(|pair| (&pair[0], &pair[1]))
            .chain(present.iter().map(|clone| (&source, clone)));
        for (first, second) in pairs {
            if json(first) != json(second) {
                return Err(MigrateError::Diverged {
                    first: first.clone(),
                    second: second.clone(),
                });
            }
        }
    }
    Ok(())
}

fn skill_databases(sources: &Sources) -> Vec<String> {
    iter::once(&sources.skill)
        .chain(&sources.clones)
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            *path != sources.history
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("sqlite3"))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|path| {
            format!(
                "se ignora la copia SQLite de la skill {}; el histórico se toma de {}",
                path.display(),
                sources.history.display()
            )
        })
        .collect()
}

fn same_data(targets: &DataFiles, staged: &DataFiles) -> Result<bool, MigrateError> {
    let same_json =
        |current: &Path, new: &Path| json(current).is_some_and(|value| Some(value) == json(new));
    Ok(same_json(&targets.providers, &staged.providers)
        && same_json(&targets.policy, &staged.policy)
        && targets.history.exists()
        && history::content(&targets.history)? == history::content(&staged.history)?)
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn env_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
