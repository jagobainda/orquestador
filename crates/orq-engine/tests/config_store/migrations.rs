use std::fs;
use std::path::Path;
use std::thread;

use orq_engine::store::legacy::{
    History, HistoryError, SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_VERSION,
};
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;

fn schema(path: &Path) -> Vec<(String, String, Option<String>)> {
    let raw = Connection::open(path).unwrap();
    let mut statement = raw
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn version(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn python_style(path: &Path, statements: &str, version: i64) {
    let raw = Connection::open(path).unwrap();
    for statement in statements
        .split(';')
        .filter(|statement| !statement.trim().is_empty())
    {
        raw.execute(statement, []).unwrap();
    }
    raw.pragma_update(None, "user_version", version).unwrap();
}

fn seeded(path: &Path, statements: &str, version: i64) {
    python_style(path, statements, version);
    let raw = Connection::open(path).unwrap();
    raw.execute_batch(
        "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
         VALUES ('E1', '2026-11-05T10:00:00+00:00', 'claude', 'claude-opus-5-5');
         INSERT INTO tareas VALUES ('E1', 'T1', 'implementacion', '[\"testing\"]', NULL, 2, 'baja', NULL);
         INSERT INTO asignaciones (ejecucion_id, tarea_id, intento, proveedor, modelo, adaptador, inicio, estado) \
         VALUES ('E1', 'T1', 1, 'codex', 'gpt-6.1-sol', 'codex-cli', '2026-11-05T10:00:00+00:00', 'terminado');",
    )
    .unwrap();
}

fn fresh_schema(dir: &Path) -> Vec<(String, String, Option<String>)> {
    let path = dir.join("fresh.sqlite3");
    drop(History::open(&path).unwrap());
    schema(&path)
}

#[test]
fn new_database_matches_python_created_schema_byte_for_byte() {
    let dir = TempDir::new().unwrap();
    let python = dir.path().join("python.sqlite3");
    python_style(&python, &format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}"), 3);
    assert_eq!(fresh_schema(dir.path()), schema(&python));
    assert_eq!(version(&dir.path().join("fresh.sqlite3")), SCHEMA_VERSION);
}

#[test]
fn absent_or_empty_history_reads_as_no_data_without_writing() {
    let dir = TempDir::new().unwrap();
    let absent = dir.path().join("nuevo").join("h.sqlite3");
    assert!(History::open_read(&absent).unwrap().is_none());
    assert!(!absent.parent().unwrap().exists());
    let empty = dir.path().join("vacio.sqlite3");
    fs::write(&empty, b"").unwrap();
    assert!(History::open_read(&empty).unwrap().is_none());
    assert_eq!(fs::metadata(&empty).unwrap().len(), 0);
    drop(History::open(&empty).unwrap());
    assert_eq!(version(&empty), SCHEMA_VERSION);
}

#[test]
fn version_one_and_two_files_migrate_to_the_current_schema() {
    let dir = TempDir::new().unwrap();
    let expected = fresh_schema(dir.path());
    for (name, statements, start) in [
        ("v1.sqlite3", SCHEMA_V1.to_owned(), 1),
        ("v2.sqlite3", format!("{SCHEMA_V1}{SCHEMA_V2}"), 2),
    ] {
        let path = dir.path().join(name);
        seeded(&path, &statements, start);
        let history = History::open_read(&path).unwrap().unwrap();
        assert_eq!(version(&path), SCHEMA_VERSION, "{name}");
        assert_eq!(schema(&path), expected, "{name}");
        let rows = history.assignments_with_evaluations(None, None).unwrap();
        assert_eq!(rows.len(), 1, "{name}");
        assert_eq!(rows[0]["pid"], json!(null), "{name}");
        assert_eq!(rows[0]["categorias"], json!(["testing"]), "{name}");
        let mode: String = Connection::open(&path)
            .unwrap()
            .pragma_query_value(None, "journal_mode", |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "wal", "{name}");
    }
}

#[test]
fn reading_a_current_history_never_writes_it() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.sqlite3");
    let mut writer = History::open(&path).unwrap();
    writer
        .record_execution(
            json!({"id": "E", "orquestador_proveedor": "p", "orquestador_modelo": "m"})
                .as_object()
                .unwrap(),
        )
        .unwrap();
    drop(writer);
    let before = fs::read(&path).unwrap();
    let mut reader = History::open_read(&path).unwrap().unwrap();
    assert!(reader.history(20).unwrap().is_empty());
    assert!(reader.model_states().unwrap().authorized.is_empty());
    let write = reader.record_execution(
        json!({"id": "F", "orquestador_proveedor": "p", "orquestador_modelo": "m"})
            .as_object()
            .unwrap(),
    );
    assert!(matches!(write, Err(HistoryError::Sqlite(_))));
    drop(reader);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn newer_schema_is_rejected_for_reads_and_writes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.sqlite3");
    let raw = Connection::open(&path).unwrap();
    raw.execute_batch(SCHEMA_V1).unwrap();
    raw.pragma_update(None, "user_version", 4).unwrap();
    drop(raw);
    let before = fs::read(&path).unwrap();
    let expected = "histórico con esquema 4, más nuevo que este código (3)";
    assert_eq!(
        History::open_read(&path).err().unwrap().to_string(),
        expected
    );
    assert_eq!(History::open(&path).err().unwrap().to_string(), expected);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn concurrent_first_opens_create_a_single_schema() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nuevo.sqlite3");
    thread::scope(|scope| {
        let openers: Vec<_> = (0..6)
            .map(|_| scope.spawn(|| History::open(&path).map(drop)))
            .collect();
        for opener in openers {
            opener.join().unwrap().unwrap();
        }
    });
    assert_eq!(version(&path), SCHEMA_VERSION);
    assert_eq!(schema(&path), fresh_schema(dir.path()));
}

#[test]
fn an_uncopyable_legacy_history_keeps_its_io_cause() {
    use std::error::Error;
    use std::io;

    use orq_engine::providers::REGISTRY;
    use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
    use orq_engine::store::migrate::{MigrateError, Sources, import_legacy};
    use orq_engine::store::paths::{DataRoot, PathEnv};

    let dir = TempDir::new().unwrap();
    let skill = dir.path().join("skill");
    fs::create_dir(&skill).unwrap();
    fs::write(skill.join("proveedores.json"), DEFAULT_PROVIDERS).unwrap();
    fs::write(skill.join("politica.json"), DEFAULT_POLICY).unwrap();
    let history = dir.path().join("ausente.sqlite3");
    let sources = Sources {
        skill,
        clones: Vec::new(),
        history: history.clone(),
    };
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(dir.path().join("datos").into()),
        ..PathEnv::default()
    })
    .unwrap();
    let lock = root.lock_exclusive().unwrap();
    let error = import_legacy(&lock, &root, &sources, false, &REGISTRY.validation()).unwrap_err();
    assert!(matches!(error, MigrateError::Snapshot { .. }), "{error:?}");
    let cause = error
        .source()
        .and_then(|source| source.downcast_ref::<io::Error>())
        .unwrap();
    assert_eq!(cause.kind(), io::ErrorKind::NotFound);
    assert_eq!(
        error.to_string(),
        format!(
            "no se puede copiar con seguridad el histórico {}: {cause}",
            history.display()
        )
    );
}
