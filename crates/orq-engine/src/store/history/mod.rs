mod query;
mod record;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use orq_core::selection::RegisteredAuthorization;
use orq_core::time::utc_seconds;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, ErrorCode, MAIN_DB, OpenFlags, Params, TransactionBehavior, params};
use rusqlite_migration::{M, Migrations};
use serde_json::{Map, Value};

use super::quiescent::{copy_quiescent, is_sharing_conflict, with_suffix};

use query::{AUTHORIZATION_COLUMNS, registered_authorization};
pub use query::{AssignedModel, ModelKey, ModelStates, ProgressSnapshot, RegisteredModel};
pub(crate) use record::normalized_tokens;
pub use record::{AssignmentChecks, ModelDecision};

pub type Row = Map<String, Value>;

pub const SCHEMA_VERSION: i64 = 5;
pub(super) const BUSY_TIMEOUT: Duration = Duration::from_secs(30);
pub const SOURCES: [&str; 4] = ["usuario", "objetiva", "revision", "orquestador"];
pub const RESULTS: [&str; 3] = ["exito", "parcial", "fallo"];
pub const ASSIGNMENT_STATES: [&str; 5] =
    ["lanzado", "terminado", "fallido", "timeout", "cancelado"];

pub const SCHEMA_V1: &str = "
CREATE TABLE ejecuciones (
  id TEXT PRIMARY KEY,
  fecha TEXT NOT NULL,
  orquestador_proveedor TEXT NOT NULL,
  orquestador_modelo TEXT NOT NULL,
  orquestador_version TEXT,
  scratchpad TEXT,
  estado TEXT NOT NULL DEFAULT 'en_curso'
);
CREATE TABLE tareas (
  ejecucion_id TEXT NOT NULL REFERENCES ejecuciones(id),
  id TEXT NOT NULL,
  rol TEXT NOT NULL,
  categorias TEXT NOT NULL,
  subcategoria TEXT,
  complejidad INTEGER NOT NULL CHECK (complejidad BETWEEN 1 AND 5),
  criticidad TEXT NOT NULL,
  descripcion TEXT,
  PRIMARY KEY (ejecucion_id, id)
);
CREATE TABLE selecciones (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL,
  tarea_id TEXT NOT NULL,
  fecha TEXT NOT NULL,
  proveedor TEXT,
  modelo TEXT,
  accion TEXT,
  exploracion INTEGER NOT NULL DEFAULT 0,
  confianza TEXT,
  motivo TEXT,
  candidatos TEXT,
  FOREIGN KEY (ejecucion_id, tarea_id) REFERENCES tareas(ejecucion_id, id)
);
CREATE TABLE asignaciones (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL,
  tarea_id TEXT NOT NULL,
  intento INTEGER NOT NULL,
  seleccion_id INTEGER REFERENCES selecciones(id),
  proveedor TEXT NOT NULL,
  modelo TEXT NOT NULL,
  version_modelo TEXT,
  familia TEXT,
  esfuerzo TEXT,
  adaptador TEXT NOT NULL,
  exploracion INTEGER NOT NULL DEFAULT 0,
  escalado_desde INTEGER REFERENCES asignaciones(id),
  inicio TEXT NOT NULL,
  fin TEXT,
  duracion_s REAL,
  estado TEXT NOT NULL,
  causa_fallo TEXT,
  codigo_salida INTEGER,
  metricas TEXT,
  evidencias TEXT,
  FOREIGN KEY (ejecucion_id, tarea_id) REFERENCES tareas(ejecucion_id, id),
  UNIQUE (ejecucion_id, tarea_id, intento)
);
CREATE TABLE evaluaciones (
  id INTEGER PRIMARY KEY,
  asignacion_id INTEGER NOT NULL REFERENCES asignaciones(id),
  fecha TEXT NOT NULL,
  fuente TEXT NOT NULL,
  evaluador TEXT,
  confianza REAL NOT NULL CHECK (confianza BETWEEN 0 AND 1),
  resultado TEXT NOT NULL,
  calidad REAL CHECK (calidad BETWEEN 0 AND 1),
  cumplimiento_requisitos REAL CHECK (cumplimiento_requisitos BETWEEN 0 AND 1),
  cumplimiento_instrucciones REAL CHECK (cumplimiento_instrucciones BETWEEN 0 AND 1),
  pruebas_ok INTEGER,
  pruebas_fallidas INTEGER,
  iteraciones INTEGER NOT NULL DEFAULT 1,
  correcciones INTEGER NOT NULL DEFAULT 0,
  intervenciones_humanas INTEGER NOT NULL DEFAULT 0,
  notas TEXT,
  evidencias TEXT
);
CREATE INDEX ix_asig_modelo ON asignaciones(proveedor, modelo, version_modelo);
CREATE INDEX ix_eval_asig ON evaluaciones(asignacion_id);
";

pub const SCHEMA_V2: &str = "
CREATE TABLE IF NOT EXISTS autorizaciones_modelos (
  proveedor TEXT NOT NULL,
  modelo TEXT NOT NULL,
  version_modelo TEXT NOT NULL DEFAULT '',
  estado TEXT NOT NULL CHECK (estado IN ('autorizado', 'baneado')),
  fecha TEXT NOT NULL,
  motivo TEXT,
  PRIMARY KEY (proveedor, modelo, version_modelo)
);
";

pub const SCHEMA_V3: &str = "
ALTER TABLE asignaciones ADD COLUMN pid INTEGER;
";

pub const SCHEMA_V4: &str = "
ALTER TABLE ejecuciones ADD COLUMN modo TEXT NOT NULL DEFAULT 'normal' CHECK (modo IN ('normal', 'noche'));
";

pub const SCHEMA_V5: &str = "
CREATE TABLE IF NOT EXISTS autorizaciones_ejecucion (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL REFERENCES ejecuciones(id),
  familia TEXT NOT NULL,
  tareas TEXT,
  max_lanzamientos INTEGER CHECK (max_lanzamientos IS NULL OR max_lanzamientos >= 1),
  fecha TEXT NOT NULL,
  UNIQUE (ejecucion_id, familia)
);
ALTER TABLE asignaciones ADD COLUMN autorizacion_id INTEGER REFERENCES autorizaciones_ejecucion(id);
";

static STEPS: [M<'static>; 5] = [
    M::up(SCHEMA_V1),
    M::up(SCHEMA_V2),
    M::up(SCHEMA_V3),
    M::up(SCHEMA_V4),
    M::up(SCHEMA_V5),
];
static MIGRATIONS: Migrations<'static> = Migrations::from_slice(&STEPS);

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("{0}")]
    Rejected(String),
    #[error("falta '{0}'")]
    MissingKey(&'static str),
    #[error("error del histórico SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("error al migrar el histórico: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("JSON no válido en el histórico: {0}")]
    Json(#[from] serde_json::Error),
    #[error("no se pudo preparar el histórico: {0}")]
    Io(#[from] io::Error),
    #[error(
        "{} tiene el esquema {version}; mígralo con 'orq historial' y repite",
        path.display()
    )]
    Outdated { path: PathBuf, version: i64 },
    #[error(
        "{} se está escribiendo y no se pudo copiar de forma coherente ({source}); repite cuando termine",
        path.display()
    )]
    Busy { path: PathBuf, source: io::Error },
    #[error(
        "{} tiene una transacción sin terminar en {}; repite cuando termine",
        path.display(),
        journal.display()
    )]
    PendingJournal { path: PathBuf, journal: PathBuf },
    #[error(
        "{}no se pudo borrar la copia temporal {}: {source}",
        primary.as_ref().map(|primary| format!("{primary}; además, ")).unwrap_or_default(),
        dir.display()
    )]
    Cleanup {
        dir: PathBuf,
        source: io::Error,
        primary: Option<Box<HistoryError>>,
    },
}

const EXECUTION_FILTER: &str = "(?1 IS NULL OR substr(fecha, 1, 10) >= ?1) \
     AND (?2 IS NULL OR substr(fecha, 1, 10) <= ?2) AND (?3 IS NULL OR id = ?3)";
const SNAPSHOT_NAME: &str = "historico.sqlite3";
const TASK_JOIN: &str = "JOIN tareas t ON t.ejecucion_id = a.ejecucion_id AND t.id = a.tarea_id";

pub struct History {
    conn: Connection,
}

#[derive(Default)]
pub struct FlowRows {
    pub executions: Vec<Row>,
    pub assignments: Vec<Row>,
    pub evaluations: Vec<Row>,
    pub authorizations: Vec<(String, RegisteredAuthorization)>,
}

impl History {
    pub fn open(path: &Path) -> Result<Self, HistoryError> {
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut conn = open_literal(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        configure(&conn)?;
        let version = user_version(&conn)?;
        check_supported(version)?;
        enable_wal(&conn)?;
        conn.set_transaction_behavior(TransactionBehavior::Immediate);
        if version < SCHEMA_VERSION {
            migrate(&mut conn)?;
        }
        Ok(Self { conn })
    }

    pub fn open_read(path: &Path) -> Result<Option<Self>, HistoryError> {
        if !path.try_exists()? {
            return Ok(None);
        }
        let conn = open_literal(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.pragma_update(None, "query_only", "ON")?;
        match readable(conn)? {
            (0, _) => Ok(None),
            (SCHEMA_VERSION, conn) => Ok(Some(Self { conn })),
            (version, conn) if version == SCHEMA_VERSION - 1 && conn.is_readonly(MAIN_DB)? => {
                Ok(Some(Self { conn }))
            }
            (_, conn) => {
                drop(conn);
                Self::open(path).map(Some)
            }
        }
    }

    pub fn read_snapshot<T>(
        path: &Path,
        read: impl FnOnce(&Self) -> Result<T, HistoryError>,
    ) -> Result<Option<T>, HistoryError> {
        let path = std::path::absolute(path)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let resolved = path.canonicalize()?;
        reject_pending_journal(&path, &resolved)?;
        let staging = tempfile::tempdir()?;
        let dir = staging.path().to_path_buf();
        let result = Self::read_copy(&path, &resolved, &dir.join(SNAPSHOT_NAME), read);
        match (result, staging.close()) {
            (result, Ok(())) => result,
            (result, Err(source)) => Err(HistoryError::Cleanup {
                dir,
                source,
                primary: result.err().map(Box::new),
            }),
        }
    }

    fn read_copy<T>(
        path: &Path,
        resolved: &Path,
        copy: &Path,
        read: impl FnOnce(&Self) -> Result<T, HistoryError>,
    ) -> Result<Option<T>, HistoryError> {
        copy_quiescent(resolved, copy).map_err(|source| {
            if is_sharing_conflict(&source) {
                HistoryError::Busy {
                    path: path.to_path_buf(),
                    source,
                }
            } else {
                HistoryError::Io(source)
            }
        })?;
        reject_pending_journal(path, copy)?;
        let conn = open_literal(copy, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        match readable(conn)? {
            (0, _) => Ok(None),
            (SCHEMA_VERSION, conn) => read(&Self { conn }).map(Some),
            (version, _) => Err(HistoryError::Outdated {
                path: path.to_path_buf(),
                version,
            }),
        }
    }

    pub fn flow(
        &self,
        since: Option<&str>,
        until: Option<&str>,
        execution: Option<&str>,
    ) -> Result<FlowRows, HistoryError> {
        let filter = params![since, until, execution];
        Ok(FlowRows {
            executions: self.rows(
                &format!(
                    "SELECT id, fecha, estado FROM ejecuciones WHERE {EXECUTION_FILTER} ORDER BY fecha, id"
                ),
                filter,
            )?,
            assignments: self.rows(
                &format!(
                    "SELECT a.ejecucion_id, t.rol, a.estado, a.causa_fallo, COUNT(*) AS asignaciones, \
                     TOTAL(a.duracion_s) AS duracion_s FROM asignaciones a {TASK_JOIN} \
                     WHERE a.ejecucion_id IN (SELECT id FROM ejecuciones WHERE {EXECUTION_FILTER}) \
                     GROUP BY a.ejecucion_id, t.rol, a.estado, a.causa_fallo"
                ),
                filter,
            )?,
            evaluations: self.rows(
                &format!(
                    "SELECT a.ejecucion_id, e.fuente, e.resultado, COUNT(*) AS evaluaciones, \
                     SUM(e.correcciones) AS correcciones, \
                     SUM(e.intervenciones_humanas) AS intervenciones_humanas \
                     FROM evaluaciones e JOIN asignaciones a ON a.id = e.asignacion_id {TASK_JOIN} \
                     WHERE a.ejecucion_id IN (SELECT id FROM ejecuciones WHERE {EXECUTION_FILTER}) \
                     GROUP BY a.ejecucion_id, e.fuente, e.resultado"
                ),
                filter,
            )?,
            authorizations: self
                .conn
                .prepare(&format!(
                    "SELECT {AUTHORIZATION_COLUMNS}, au.ejecucion_id FROM autorizaciones_ejecucion au \
                     WHERE au.ejecucion_id IN (SELECT id FROM ejecuciones WHERE {EXECUTION_FILTER}) \
                     ORDER BY au.ejecucion_id, au.familia"
                ))?
                .query_map(filter, |row| Ok((row.get(5)?, registered_authorization(row)?)))?
                .collect::<Result<_, _>>()?,
        })
    }

    fn rows(&self, sql: &str, params: impl Params) -> Result<Vec<Row>, HistoryError> {
        let mut statement = self.conn.prepare(sql)?;
        let names: Vec<String> = statement.column_names().map(String::from).collect();
        let rows = statement.query_map(params, |row| {
            names
                .iter()
                .enumerate()
                .map(|(index, name)| Ok((name.clone(), json_value(row.get_ref(index)?))))
                .collect()
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

fn reject_pending_journal(path: &Path, database: &Path) -> Result<(), HistoryError> {
    if with_suffix(database, "-journal").try_exists()? {
        return Err(HistoryError::PendingJournal {
            path: path.to_path_buf(),
            journal: with_suffix(path, "-journal"),
        });
    }
    Ok(())
}

fn open_literal(path: &Path, flags: OpenFlags) -> Result<Connection, HistoryError> {
    Ok(Connection::open_with_flags(
        std::path::absolute(path)?,
        flags | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?)
}

fn readable(conn: Connection) -> Result<(i64, Connection), HistoryError> {
    configure(&conn)?;
    let version = user_version(&conn)?;
    check_supported(version)?;
    Ok((version, conn))
}

pub(super) fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", "ON")
}

pub(super) fn enable_wal(conn: &Connection) -> rusqlite::Result<()> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        match conn
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))
        {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            result => return result.map(drop),
        }
    }
}

pub(super) fn user_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

fn check_supported(version: i64) -> Result<(), HistoryError> {
    if version > SCHEMA_VERSION {
        return Err(HistoryError::Rejected(format!(
            "histórico con esquema {version}, más nuevo que este código ({SCHEMA_VERSION})"
        )));
    }
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<(), HistoryError> {
    match MIGRATIONS.to_latest(conn) {
        Err(_) if user_version(conn)? == SCHEMA_VERSION => Ok(()),
        result => Ok(result?),
    }
}

fn now() -> String {
    utc_seconds(Utc::now())
}

fn json_value(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(integer) => integer.into(),
        ValueRef::Real(real) => real.into(),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            String::from_utf8_lossy(bytes).into_owned().into()
        }
    }
}

fn sql(value: &Value) -> rusqlite::Result<SqlValue> {
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(boolean) => SqlValue::Integer(i64::from(*boolean)),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => SqlValue::Integer(integer),
            None => SqlValue::Real(number.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(text) => SqlValue::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "valor JSON compuesto en un campo escalar del histórico".into(),
            ));
        }
    })
}

fn field<'a>(data: &'a Row, key: &str) -> &'a Value {
    data.get(key).unwrap_or(&Value::Null)
}

fn required<'a>(data: &'a Row, key: &'static str) -> Result<&'a Value, HistoryError> {
    data.get(key).ok_or(HistoryError::MissingKey(key))
}

fn rejected(message: impl Into<String>) -> HistoryError {
    HistoryError::Rejected(message.into())
}
