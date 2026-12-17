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
    Connection::open_with_flags(
        immutable_uri(text),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

fn immutable_uri(path: &str) -> String {
    let path = match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(path).to_owned(),
    };
    let path = path
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    let root = if path.starts_with("//") {
        "//"
    } else if path.starts_with('/') {
        ""
    } else {
        "/"
    };
    format!("file:{root}{path}?mode=ro&immutable=1")
}

#[cfg(test)]
mod tests {
    use super::immutable_uri;

    #[test]
    fn immutable_uri_keeps_drive_unix_and_share_paths_openable() {
        for (path, uri) in [
            (r"C:\datos\h.sqlite3", "file:/C:/datos/h.sqlite3"),
            (r"\\?\C:\datos\h.sqlite3", "file:/C:/datos/h.sqlite3"),
            (
                r"\\?\UNC\nas\equipo\h.sqlite3",
                "file:////nas/equipo/h.sqlite3",
            ),
            (r"\\nas\equipo\h.sqlite3", "file:////nas/equipo/h.sqlite3"),
            ("/home/u/h.sqlite3", "file:/home/u/h.sqlite3"),
            (r"C:\a%b?c#d.sqlite3", "file:/C:/a%25b%3fc%23d.sqlite3"),
        ] {
            assert_eq!(immutable_uri(path), format!("{uri}?mode=ro&immutable=1"));
        }
    }
}
