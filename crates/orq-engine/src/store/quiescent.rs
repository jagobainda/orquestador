use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
const FILE_SHARE_READ: u32 = 1;
const COPIED_SUFFIXES: [&str; 3] = ["", "-wal", "-journal"];

pub(crate) fn copy_quiescent(source: &Path, copy: &Path) -> io::Result<()> {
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

#[cfg(windows)]
pub(crate) fn is_sharing_conflict(error: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    error
        .raw_os_error()
        .and_then(|code| u32::try_from(code).ok())
        .is_some_and(|code| [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].contains(&code))
}

#[cfg(not(windows))]
pub(crate) fn is_sharing_conflict(_: &io::Error) -> bool {
    false
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}
