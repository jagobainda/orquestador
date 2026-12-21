use std::fs;
use std::path::Path;
use std::thread;

use orq_core::selection::ExecutionMode;
use orq_engine::store::history::{
    History, HistoryError, SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5, SCHEMA_VERSION,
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

fn script_schema(path: &Path, statements: &str, version: i64) {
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
    script_schema(path, statements, version);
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
fn new_database_matches_the_script_created_schema_byte_for_byte() {
    let dir = TempDir::new().unwrap();
    let scripted = dir.path().join("script.sqlite3");
    script_schema(
        &scripted,
        &format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}{SCHEMA_V4}{SCHEMA_V5}"),
        SCHEMA_VERSION,
    );
    assert_eq!(fresh_schema(dir.path()), schema(&scripted));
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
    assert!(reader.history(20, None).unwrap().is_empty());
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
    raw.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(raw);
    let before = fs::read(&path).unwrap();
    let expected = format!(
        "histórico con esquema {}, más nuevo que este código ({SCHEMA_VERSION})",
        SCHEMA_VERSION + 1
    );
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
fn version_three_executions_migrate_to_normal_mode() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("v3.sqlite3");
    seeded(&path, &format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}"), 3);
    let history = History::open_read(&path).unwrap().unwrap();
    assert_eq!(version(&path), SCHEMA_VERSION);
    assert_eq!(schema(&path), fresh_schema(dir.path()));
    assert_eq!(
        history.execution_mode("E1").unwrap(),
        Some(ExecutionMode::Normal)
    );
    assert_eq!(history.execution_mode("E2").unwrap(), None);
    let stored: String = Connection::open(&path)
        .unwrap()
        .query_row("SELECT modo FROM ejecuciones WHERE id='E1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(stored, "normal");
    assert_eq!(
        history
            .assignments_with_evaluations(None, None)
            .unwrap()
            .len(),
        1
    );
}

#[allow(clippy::permissions_set_readonly_false)]
fn set_read_only(path: &Path, read_only: bool) {
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions).unwrap();
}

#[test]
fn read_only_version_two_and_three_histories_still_need_their_migration() {
    let dir = TempDir::new().unwrap();
    for (name, statements, start) in [
        ("v2.sqlite3", format!("{SCHEMA_V1}{SCHEMA_V2}"), 2),
        (
            "v3.sqlite3",
            format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}"),
            3,
        ),
    ] {
        let path = dir.path().join(name);
        seeded(&path, &statements, start);
        let before = fs::read(&path).unwrap();
        set_read_only(&path, true);
        let opened = History::open_read(&path);
        set_read_only(&path, false);
        assert!(opened.is_err(), "{name}");
        assert_eq!(version(&path), start, "{name}");
        assert_eq!(fs::read(&path).unwrap(), before, "{name}");
    }
}

fn version_four(path: &Path) {
    seeded(
        path,
        &format!("{SCHEMA_V1}{SCHEMA_V2}{SCHEMA_V3}{SCHEMA_V4}"),
        4,
    );
    Connection::open(path)
        .unwrap()
        .execute_batch(
            "UPDATE ejecuciones SET modo='noche' WHERE id='E1';
             UPDATE asignaciones SET pid=42 WHERE id=1;
             INSERT INTO evaluaciones (asignacion_id, fecha, fuente, confianza, resultado, calidad) \
             VALUES (1, '2026-11-05T11:00:00+00:00', 'usuario', 1, 'exito', 0.9);
             INSERT INTO autorizaciones_modelos VALUES ('codex', 'gpt-6.1-sol', '', 'autorizado', \
             '2026-11-05T09:00:00+00:00', NULL);",
        )
        .unwrap();
}

fn table_rows(path: &Path, table: &str, columns: &str) -> Vec<String> {
    let raw = Connection::open(path).unwrap();
    let mut statement = raw
        .prepare(&format!(
            "SELECT json_array({columns}) FROM {table} ORDER BY rowid"
        ))
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn version_four_history_migrates_to_five_without_losing_rows() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("v4.sqlite3");
    version_four(&path);
    let tables = [
        (
            "ejecuciones",
            "id, fecha, orquestador_proveedor, orquestador_modelo, estado, modo",
        ),
        (
            "tareas",
            "ejecucion_id, id, rol, categorias, complejidad, criticidad",
        ),
        (
            "asignaciones",
            "id, ejecucion_id, tarea_id, intento, proveedor, modelo, adaptador, inicio, estado, pid",
        ),
        (
            "evaluaciones",
            "id, asignacion_id, fuente, confianza, resultado, calidad",
        ),
        (
            "autorizaciones_modelos",
            "proveedor, modelo, version_modelo, estado, fecha",
        ),
    ];
    let before: Vec<_> = tables
        .iter()
        .map(|(table, columns)| table_rows(&path, table, columns))
        .collect();

    let history = History::open(&path).unwrap();
    assert_eq!(version(&path), SCHEMA_VERSION);
    assert_eq!(schema(&path), fresh_schema(dir.path()));
    for ((table, columns), rows) in tables.iter().zip(&before) {
        assert_eq!(&table_rows(&path, table, columns), rows, "{table}");
    }
    assert_eq!(
        table_rows(&path, "asignaciones", "autorizacion_id"),
        ["[null]"]
    );
    assert!(history.execution_authorizations("E1").unwrap().is_empty());
    assert_eq!(history.assignment_authorization(1).unwrap(), None);
    assert_eq!(
        history.execution_mode("E1").unwrap(),
        Some(ExecutionMode::Night)
    );
}

#[test]
fn a_read_only_version_four_history_reads_without_authorizations_or_migration() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("v4.sqlite3");
    version_four(&path);
    let before = fs::read(&path).unwrap();
    set_read_only(&path, true);
    let history = History::open_read(&path).unwrap().unwrap();
    assert_eq!(
        history.execution_mode("E1").unwrap(),
        Some(ExecutionMode::Night)
    );
    assert!(history.execution_authorizations("E1").unwrap().is_empty());
    assert_eq!(history.assignment_authorization(1).unwrap(), None);
    assert_eq!(history.history(20, None).unwrap().len(), 1);
    assert_eq!(
        history
            .assignments_with_evaluations(None, None)
            .unwrap()
            .len(),
        1
    );
    drop(history);
    assert_eq!(version(&path), 4);
    assert_eq!(fs::read(&path).unwrap(), before);
    set_read_only(&path, false);
}
