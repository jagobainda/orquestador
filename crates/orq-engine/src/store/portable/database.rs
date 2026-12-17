use std::io;
use std::path::Path;

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};

use super::{HISTORY, PortableError, invalid};
use crate::store::history::BUSY_TIMEOUT;

pub(crate) fn snapshot(source: &Path, destination: &Path) -> Result<(), PortableError> {
    let target = destination
        .to_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "ruta no UTF-8"))?;
    let conn = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.execute("VACUUM INTO ?1", [target])?;
    Ok(())
}

pub(super) fn check_integrity(path: &Path) -> Result<(), PortableError> {
    untrusted(path, integrity)
}

fn untrusted<T>(
    path: &Path,
    check: impl FnOnce(&Connection) -> Result<T, PortableError>,
) -> Result<T, PortableError> {
    let opened = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .and_then(|conn| {
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
        Ok(conn)
    });
    opened
        .map_err(PortableError::from)
        .and_then(|conn| check(&conn))
        .map_err(|error| match error {
            PortableError::Sqlite(error) => {
                invalid(format!("{HISTORY} no es una base de datos válida: {error}"))
            }
            error => error,
        })
}

fn integrity(conn: &Connection) -> Result<(), PortableError> {
    let report: Vec<String> = conn
        .prepare("PRAGMA integrity_check")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if report != ["ok"] {
        return Err(invalid(format!(
            "{HISTORY} no supera la comprobación de integridad"
        )));
    }
    Ok(())
}
