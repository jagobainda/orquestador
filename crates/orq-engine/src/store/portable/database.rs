use std::io;
use std::path::Path;

use orq_core::secrets::contains_secret;
use rusqlite::config::DbConfig;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};

use super::{HISTORY, PortableError, Sha, invalid};
use crate::store::legacy::{
    BUSY_TIMEOUT, SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_VERSION, user_version,
};

const SCHEMA_SHAPE: &str = "
SELECT 'object', type, name, tbl_name, NULL, NULL, NULL, NULL
  FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*'
UNION ALL
SELECT 'column', m.name, c.cid, c.name, c.type, c.\"notnull\", c.dflt_value, c.pk
  FROM sqlite_schema m, pragma_table_xinfo(m.name) c WHERE m.type = 'table'
UNION ALL
SELECT 'foreign', m.name, f.id, f.seq, f.\"table\", f.\"from\", f.\"to\", f.on_update || f.on_delete || f.match
  FROM sqlite_schema m, pragma_foreign_key_list(m.name) f WHERE m.type = 'table'
UNION ALL
SELECT 'index', m.name, i.name, i.\"unique\", i.origin, i.partial, NULL, NULL
  FROM sqlite_schema m, pragma_index_list(m.name) i WHERE m.type = 'table'
UNION ALL
SELECT 'key', i.name, k.seqno, k.cid, k.name, k.\"desc\", k.coll, k.key
  FROM sqlite_schema m, pragma_index_list(m.name) i, pragma_index_xinfo(i.name) k
  WHERE m.type = 'table'
ORDER BY 1, 2, 3, 4, 5, 6, 7, 8
";

pub(crate) type Content = (i64, Vec<(String, Vec<Vec<Value>>)>);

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

pub(crate) fn inspect(path: &Path) -> Result<i64, PortableError> {
    untrusted(path, |conn| {
        let version = user_version(conn)?;
        if !(1..=SCHEMA_VERSION).contains(&version) {
            return Err(invalid(format!(
                "{HISTORY} tiene el esquema {version}; se admiten del 1 al {SCHEMA_VERSION}"
            )));
        }
        if shape(conn)? != shape(&reference(version)?)? {
            return Err(invalid(format!(
                "el esquema de {HISTORY} no coincide con el esquema {version}"
            )));
        }
        integrity(conn)?;
        if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(invalid(format!("{HISTORY} tiene claves externas rotas")));
        }
        scan_secrets(conn)?;
        Ok(version)
    })
}

pub(crate) fn content(path: &Path) -> rusqlite::Result<Content> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let version = user_version(&conn)?;
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*' ORDER BY name",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let rows = tables
        .into_iter()
        .map(|table| {
            let rows = table_rows(&conn, &table)?;
            Ok((table, rows))
        })
        .collect::<rusqlite::Result<_>>()?;
    Ok((version, rows))
}

pub(super) fn digest(path: &Path) -> rusqlite::Result<Sha> {
    Ok(Sha256::digest(format!("{:?}", content(path)?)).into())
}

fn table_rows(conn: &Connection, table: &str) -> rusqlite::Result<Vec<Vec<Value>>> {
    let select = format!("SELECT * FROM \"{table}\"");
    let columns = conn.prepare(&select)?.column_count();
    let order: Vec<String> = (1..=columns).map(|index| index.to_string()).collect();
    let mut statement = conn.prepare(&format!("{select} ORDER BY {}", order.join(", ")))?;
    statement
        .query_map([], |row| (0..columns).map(|index| row.get(index)).collect())?
        .collect()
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

fn reference(version: i64) -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    for step in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3]
        .into_iter()
        .take(version as usize)
    {
        conn.execute_batch(step)?;
    }
    Ok(conn)
}

fn shape(conn: &Connection) -> rusqlite::Result<Vec<Vec<Value>>> {
    let mut statement = conn.prepare(SCHEMA_SHAPE)?;
    let columns = statement.column_count();
    statement
        .query_map([], |row| (0..columns).map(|index| row.get(index)).collect())?
        .collect()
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

fn scan_secrets(conn: &Connection) -> Result<(), PortableError> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in tables {
        let mut statement = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
        let columns: Vec<String> = statement.column_names().map(String::from).collect();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            for (index, column) in columns.iter().enumerate() {
                if let ValueRef::Text(bytes) | ValueRef::Blob(bytes) = row.get_ref(index)?
                    && contains_secret(&String::from_utf8_lossy(bytes))
                {
                    return Err(PortableError::Unsafe(format!(
                        "{HISTORY} ({table}.{column})"
                    )));
                }
            }
        }
    }
    Ok(())
}
