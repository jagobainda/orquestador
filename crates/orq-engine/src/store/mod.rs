pub mod config;
pub mod legacy;
pub mod migrate;
pub mod paths;
pub mod portable;
mod quiescent;

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

pub(crate) fn open_immutable(path: &Path) -> rusqlite::Result<Connection> {
    let text = path
        .to_str()
        .ok_or_else(|| rusqlite::Error::InvalidPath(path.to_path_buf()))?;
    let text = text
        .strip_prefix(r"\\?\")
        .unwrap_or(text)
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let root = if text.starts_with('/') { "" } else { "/" };
    Connection::open_with_flags(
        format!("file:{root}{text}?mode=ro&immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}
