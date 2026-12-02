use orq_engine::store::app::{AppStore, AppStoreError, SCHEMA_VERSION};
use rusqlite::Connection;
use uuid::Uuid;

use super::{Fixture, PROJECT, message, started_run};

#[test]
fn creates_schema_one_in_wal_mode_under_the_data_root() {
    let fixture = Fixture::new();
    fixture.store();
    let raw = Connection::open(fixture.root.app_db()).unwrap();
    let version: i64 = raw
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    let journal: String = raw
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    let mut statement = raw
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(journal, "wal");
    assert_eq!(tables, ["projects", "run_events", "runs"]);
}

#[test]
fn reopening_keeps_data_and_newer_schemas_are_rejected() {
    let fixture = Fixture::new();
    let project = fixture.store().open_project(PROJECT).unwrap();
    assert_eq!(fixture.store().list_projects().unwrap(), [project]);
    Connection::open(fixture.root.app_db())
        .unwrap()
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(matches!(
        AppStore::open(&fixture.root),
        Err(AppStoreError::Rejected(_))
    ));
}

#[test]
fn projects_reopen_by_path_and_list_most_recent_first() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    let first = store.open_project(PROJECT).unwrap();
    let second = store.open_project(r"C:\proyectos\otro").unwrap();
    let reopened = store.open_project(PROJECT).unwrap();
    assert_eq!(reopened.id, first.id);
    assert!(reopened.last_opened_at > first.last_opened_at);
    assert_eq!(store.list_projects().unwrap(), [reopened.clone(), second]);
    assert_eq!(store.project(first.id).unwrap(), Some(reopened));
    assert_eq!(store.project(Uuid::new_v4()).unwrap(), None);
}

#[test]
fn unknown_projects_and_runs_are_not_found() {
    let fixture = Fixture::new();
    let mut store = fixture.store();
    assert!(matches!(
        store.create_run(Uuid::new_v4()),
        Err(AppStoreError::NotFound(_))
    ));
    let missing = Uuid::new_v4();
    assert!(matches!(
        store.append(missing, message(missing, "hola")),
        Err(AppStoreError::NotFound(_))
    ));
    started_run(&mut store);
    assert_eq!(store.snapshot(missing).unwrap(), None);
}
