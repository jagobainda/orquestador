use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use super::{HISTORY, MigrateError};
use crate::store::portable::database;

#[cfg(windows)]
const FILE_SHARE_READ: u32 = 1;
const COPIED_SUFFIXES: [&str; 3] = ["", "-wal", "-journal"];

pub(super) fn stage(source: &Path, staging: &Path, staged: &Path) -> Result<i64, MigrateError> {
    let unsafe_source = |reason: String| MigrateError::Snapshot {
        path: source.to_path_buf(),
        reason,
    };
    let raw = staging.join("origen");
    fs::create_dir(&raw)?;
    let copy = raw.join(HISTORY);
    copy_quiescent(source, &copy).map_err(|error| unsafe_source(error.to_string()))?;
    database::snapshot(&copy, staged).map_err(|error| unsafe_source(error.to_string()))?;
    Ok(database::inspect(staged)?)
}

fn copy_quiescent(source: &Path, copy: &Path) -> io::Result<()> {
    let mut handles = Vec::new();
    for suffix in COPIED_SUFFIXES {
        match open_denying_writers(&with_suffix(source, suffix)) {
            Ok(file) => handles.push((suffix, file)),
            Err(error) if !suffix.is_empty() && error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    for (suffix, file) in &mut handles {
        io::copy(file, &mut File::create_new(with_suffix(copy, suffix))?)?;
    }
    Ok(())
}

fn open_denying_writers(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, FILE_SHARE_READ);
    options.open(path)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}
