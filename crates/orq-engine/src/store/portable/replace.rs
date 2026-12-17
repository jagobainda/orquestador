use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
use uuid::Uuid;

use super::{HISTORY, NAMES, PortableError, database, invalid, paths, sha256, targets};
use crate::store::config::write_atomic;
use crate::store::paths::{DataFiles, DataRoot, ExclusiveLock, SharedLock};

const INTENT: &str = "replace.json";
const BACKUP_INDEX: &str = "backup.json";
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];

#[derive(Serialize, Deserialize)]
struct Intent {
    generation: String,
}

#[derive(Serialize, Deserialize)]
struct BackupIndex {
    files: Vec<String>,
}

pub fn replace(
    lock: &ExclusiveLock,
    root: &DataRoot,
    sources: &DataFiles,
) -> Result<PathBuf, PortableError> {
    recover(lock, root)?;
    fs::create_dir_all(root.path())?;
    let staged = paths(sources)
        .into_iter()
        .map(|source| copy_beside(source, root.path()))
        .collect::<io::Result<Vec<_>>>()?;
    let name = format!(
        "{}-{}",
        Utc::now().format("%Y%m%dT%H%M%SZ"),
        Uuid::new_v4().simple()
    );
    let generation = root.backups().join(&name);
    backup(root, &generation)?;
    let intent_path = root.backups().join(INTENT);
    write_atomic(
        &intent_path,
        &serde_json::to_vec(&Intent { generation: name }).expect("intent serializes"),
    )?;
    if let Err(error) = swap(staged, &targets(root)) {
        restore(root, &generation)?;
        fs::remove_file(&intent_path)?;
        return Err(error.into());
    }
    fs::remove_file(&intent_path)?;
    Ok(generation)
}

pub fn has_pending_recovery(root: &DataRoot) -> io::Result<bool> {
    root.backups().join(INTENT).try_exists()
}

pub fn lock_shared(root: &DataRoot) -> io::Result<SharedLock> {
    loop {
        let shared = root.lock_shared()?;
        if !has_pending_recovery(root)? {
            return Ok(shared);
        }
        drop(shared);
        recover(&root.lock_exclusive()?, root).map_err(io::Error::other)?;
    }
}

pub fn recover(_lock: &ExclusiveLock, root: &DataRoot) -> Result<bool, PortableError> {
    let intent_path = root.backups().join(INTENT);
    let bytes = match fs::read(&intent_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    let intent: Intent = serde_json::from_slice(&bytes)
        .map_err(|_| invalid(format!("{INTENT} de recuperación no válido")))?;
    if Path::new(&intent.generation).file_name() != Some(OsStr::new(&intent.generation)) {
        return Err(invalid(format!("{INTENT} de recuperación no válido")));
    }
    restore(root, &root.backups().join(&intent.generation))?;
    fs::remove_file(intent_path)?;
    Ok(true)
}

fn backup(root: &DataRoot, dir: &Path) -> Result<(), PortableError> {
    fs::create_dir_all(dir)?;
    let targets = targets(root);
    let mut files = Vec::new();
    for (name, target) in NAMES.into_iter().zip(paths(&targets)) {
        if !target.try_exists()? {
            continue;
        }
        let copy = dir.join(name);
        if name == HISTORY {
            database::snapshot(target, &copy)?;
            database::check_integrity(&copy)?;
        } else {
            io::copy(&mut File::open(target)?, &mut File::create_new(&copy)?)?;
        }
        files.push(name.to_owned());
    }
    write_atomic(
        &dir.join(BACKUP_INDEX),
        &serde_json::to_vec(&BackupIndex { files }).expect("backup index serializes"),
    )?;
    Ok(())
}

fn swap(staged: Vec<NamedTempFile>, targets: &DataFiles) -> io::Result<()> {
    remove_sidecars(&targets.history)?;
    for (file, target) in staged.into_iter().zip(paths(targets)) {
        file.persist(target).map_err(|error| error.error)?;
    }
    Ok(())
}

fn restore(root: &DataRoot, generation: &Path) -> Result<(), PortableError> {
    let index: BackupIndex = serde_json::from_slice(&fs::read(generation.join(BACKUP_INDEX))?)
        .map_err(|_| invalid(format!("{BACKUP_INDEX} del respaldo no válido")))?;
    let targets = targets(root);
    let outcomes: Vec<io::Result<()>> = NAMES
        .into_iter()
        .zip(paths(&targets))
        .map(|(name, target)| {
            let saved = index
                .files
                .iter()
                .any(|file| file == name)
                .then(|| generation.join(name));
            restore_file(saved.as_deref(), target, name == HISTORY)
        })
        .collect();
    outcomes
        .into_iter()
        .collect::<io::Result<()>>()
        .map_err(PortableError::from)
}

fn restore_file(saved: Option<&Path>, target: &Path, sqlite: bool) -> io::Result<()> {
    let unchanged = match saved {
        Some(saved) => target.try_exists()? && sha256(saved)? == sha256(target)?,
        None => !target.try_exists()?,
    };
    if unchanged {
        return Ok(());
    }
    if sqlite {
        remove_sidecars(target)?;
    }
    match saved {
        Some(saved) => copy_beside(saved, target.parent().unwrap_or(Path::new(".")))?
            .persist(target)
            .map(drop)
            .map_err(|error| error.error),
        None => fs::remove_file(target),
    }
}

fn copy_beside(source: &Path, dir: &Path) -> io::Result<NamedTempFile> {
    let mut copy = NamedTempFile::new_in(dir)?;
    io::copy(&mut File::open(source)?, copy.as_file_mut())?;
    copy.as_file().sync_all()?;
    Ok(copy)
}

fn remove_sidecars(database: &Path) -> io::Result<()> {
    for suffix in SIDECARS {
        let mut sidecar = database.as_os_str().to_owned();
        sidecar.push(suffix);
        match fs::remove_file(sidecar) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => result?,
        }
    }
    Ok(())
}
