use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

pub const DATA_DIR_ENV: &str = "ORQ_DATA_DIR";

const APP_DIR: &str = "OrquestadorDesktop";
const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
pub(crate) const SKILL_HOMES: [&str; 2] = [".claude", ".agents"];

#[derive(Debug, Clone, Default)]
pub struct PathEnv {
    pub data_dir: Option<OsString>,
    pub local_data: Option<PathBuf>,
}

impl PathEnv {
    pub fn current() -> Self {
        Self {
            data_dir: std::env::var_os(DATA_DIR_ENV),
            local_data: dirs::data_local_dir(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PathError {
    #[error("{DATA_DIR_ENV} debe ser una ruta absoluta: {}", .0.display())]
    RelativeDataDir(PathBuf),
    #[error("no se encuentra la carpeta de datos local del usuario")]
    MissingLocalData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot(PathBuf);

#[derive(Debug, Clone, Copy, Default)]
pub struct Overrides<'a> {
    pub config: Option<&'a Path>,
    pub policy: Option<&'a Path>,
    pub db: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFiles {
    pub providers: PathBuf,
    pub policy: PathBuf,
    pub history: PathBuf,
}

#[derive(Debug)]
pub struct SharedLock {
    _file: File,
}

#[derive(Debug)]
pub struct ExclusiveLock {
    _file: File,
}

impl DataRoot {
    pub fn resolve(env: &PathEnv) -> Result<Self, PathError> {
        let root = match non_empty(&env.data_dir) {
            Some(value) => {
                let path = PathBuf::from(value);
                if !path.is_absolute() {
                    return Err(PathError::RelativeDataDir(path));
                }
                path
            }
            None => env
                .local_data
                .as_ref()
                .ok_or(PathError::MissingLocalData)?
                .join(APP_DIR),
        };
        Ok(Self(root))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn providers(&self) -> PathBuf {
        self.0.join(PROVIDERS)
    }

    pub fn policy(&self) -> PathBuf {
        self.0.join(POLICY)
    }

    pub fn history(&self) -> PathBuf {
        self.0.join(HISTORY)
    }

    pub fn capacity(&self) -> PathBuf {
        self.0.join("capacity.json")
    }

    pub fn resources(&self) -> PathBuf {
        self.0.join("resources")
    }

    pub fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }

    pub fn data_lock(&self) -> PathBuf {
        self.0.join("data.lock")
    }

    pub fn server_lock(&self) -> PathBuf {
        self.0.join("server.lock")
    }

    pub fn capacity_lock(&self) -> PathBuf {
        self.0.join("capacity.lock")
    }

    pub fn files(&self, overrides: &Overrides<'_>) -> DataFiles {
        let pick =
            |explicit: Option<&Path>, default: PathBuf| explicit.map_or(default, Path::to_path_buf);
        DataFiles {
            providers: pick(overrides.config, self.providers()),
            policy: pick(overrides.policy, self.policy()),
            history: pick(overrides.db, self.history()),
        }
    }

    pub fn holds(&self, path: &Path) -> bool {
        let path = comparable(path);
        [self.providers(), self.policy(), self.history()]
            .iter()
            .any(|file| comparable(file) == path)
    }

    pub fn lock_shared(&self) -> io::Result<SharedLock> {
        let file = self.open_lock(self.data_lock())?;
        file.lock_shared()?;
        Ok(SharedLock { _file: file })
    }

    pub fn lock_exclusive(&self) -> io::Result<ExclusiveLock> {
        let file = self.open_lock(self.data_lock())?;
        file.lock()?;
        Ok(ExclusiveLock { _file: file })
    }

    pub fn lock_capacity(&self) -> io::Result<File> {
        let file = self.open_lock(self.capacity_lock())?;
        file.lock()?;
        Ok(file)
    }

    fn open_lock(&self, path: PathBuf) -> io::Result<File> {
        fs::create_dir_all(&self.0)?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    }
}

pub(crate) fn user_home() -> Option<PathBuf> {
    non_empty(&std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

fn non_empty(value: &Option<OsString>) -> Option<&OsString> {
    value.as_ref().filter(|value| !value.is_empty())
}

fn comparable(path: &Path) -> Vec<String> {
    resolve_existing(path)
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .map(|component| component.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

fn resolve_existing(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tail = Vec::new();
    let mut current = absolute.as_path();
    loop {
        if let Ok(canonical) = current.canonicalize() {
            return tail
                .iter()
                .rev()
                .fold(canonical, |path, name| path.join(name));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                current = parent;
            }
            _ => return absolute,
        }
    }
}
