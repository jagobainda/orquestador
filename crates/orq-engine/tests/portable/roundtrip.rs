use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use chrono::DateTime;
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::{SCHEMA_V1, SCHEMA_V2};
use rusqlite::Connection;
use serde_json::json;

use super::{
    Content, Fixture, HISTORY, MANIFEST, POLICY, PROVIDERS, PortableError, database_bytes, dump,
    entries, entry, insert_run, manifest, replace_entry, user_version,
};

#[test]
fn export_ships_exactly_four_entries_and_the_contract_manifest() {
    let source = Fixture::seeded("a", 3);
    let archive = source.export().unwrap();

    let names: Vec<String> = entries(&archive)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, [MANIFEST, PROVIDERS, POLICY, HISTORY]);
    let manifest = manifest(&archive);
    let keys: Vec<&String> = manifest.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "format_version",
            "app_version",
            "exported_at",
            "sqlite_user_version"
        ]
    );
    assert_eq!(manifest["format_version"], 1);
    assert_eq!(manifest["app_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(manifest["sqlite_user_version"], 3);
    let exported_at = manifest["exported_at"].as_str().unwrap();
    assert!(exported_at.ends_with('Z'));
    DateTime::parse_from_rfc3339(exported_at).unwrap();
    assert_eq!(entry(&archive, PROVIDERS), DEFAULT_PROVIDERS.as_bytes());
    assert_eq!(entry(&archive, POLICY), DEFAULT_POLICY.as_bytes());
}

#[test]
fn round_trip_into_an_empty_root_preserves_logical_content() {
    let source = Fixture::seeded("a", 4);
    let target = Fixture::empty();
    let archive = source.export().unwrap();

    let staged = target.stage(&archive).unwrap();
    assert!(!staged.will_replace());
    assert_eq!(staged.manifest().sqlite_user_version, 3);
    let backup = target.commit(staged).unwrap();

    assert_eq!(target.content(), source.content());
    assert_eq!(
        dump(&target.root.history())
            .iter()
            .map(Vec::len)
            .sum::<usize>(),
        8
    );
    assert_eq!(
        fs::read_to_string(backup.join("backup.json")).unwrap(),
        r#"{"files":[]}"#
    );
    assert!(!target.root.backups().join("replace.json").exists());
}

#[test]
fn import_replaces_existing_data_and_keeps_a_validated_backup() {
    let source = Fixture::seeded("a", 2);
    let target = Fixture::seeded("b", 5);
    target.write_config(&format!("{DEFAULT_PROVIDERS}\n"), DEFAULT_POLICY);
    let before = target.content();
    let archive = source.export().unwrap();

    let staged = target.stage(&archive).unwrap();
    assert!(staged.will_replace());
    let backup = target.commit(staged).unwrap();

    assert_eq!(target.content(), source.content());
    assert_eq!(Content::of(&backup), before);
    assert_eq!(target.generations(), [backup]);
    for sidecar in ["-wal", "-shm", "-journal"] {
        assert!(
            !target
                .root
                .path()
                .join(format!("{HISTORY}{sidecar}"))
                .exists()
        );
    }
}

#[test]
fn export_snapshot_includes_live_wal_and_stays_consistent_under_writes() {
    let source = Fixture::seeded("a", 0);
    let mut live = Connection::open(source.root.history()).unwrap();
    for index in 0..40 {
        insert_run(&mut live, &format!("wal-{index}"));
    }
    let wal = source.root.path().join(format!("{HISTORY}-wal"));
    assert!(fs::metadata(&wal).unwrap().len() > 0);

    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = Arc::clone(&stop);
        let path = source.root.history();
        thread::spawn(move || {
            let mut conn = Connection::open(path).unwrap();
            conn.busy_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            let mut written = 0;
            while !stop.load(Ordering::Relaxed) {
                insert_run(&mut conn, &format!("concurrente-{written}"));
                written += 1;
            }
            written
        })
    };

    let scratch = source.scratch();
    for attempt in 0..3 {
        let archive = source.export().unwrap();
        assert!(
            entries(&archive)
                .iter()
                .all(|(name, _)| !name.contains('-'))
        );
        let path = scratch.join(format!("snapshot-{attempt}.sqlite3"));
        fs::create_dir_all(&scratch).unwrap();
        fs::write(&path, entry(&archive, HISTORY)).unwrap();
        let tables = dump(&path);
        assert_eq!(tables[0].len(), tables[1].len());
        assert!(tables[0].len() >= 40);
        let conn = Connection::open(&path).unwrap();
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(integrity, "ok");
    }
    stop.store(true, Ordering::Relaxed);
    assert!(writer.join().unwrap() > 0);
    drop(live);
}

#[test]
fn export_without_history_ships_an_empty_current_schema() {
    let source = Fixture::empty();
    source.write_config(DEFAULT_PROVIDERS, DEFAULT_POLICY);
    let archive = source.export().unwrap();
    assert!(!source.root.history().exists());
    assert_eq!(manifest(&archive)["sqlite_user_version"], 3);

    let target = Fixture::empty();
    target.import(&archive).unwrap();
    assert!(dump(&target.root.history()).iter().all(Vec::is_empty));
    assert_eq!(user_version(&target.root.history()), 3);
}

#[test]
fn older_supported_schema_is_migrated_in_staging() {
    let source = Fixture::seeded("a", 1);
    let setup = format!(
        "{SCHEMA_V1}{SCHEMA_V2}
         INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo)
         VALUES ('antigua', '2026-01-01T00:00:00+00:00', 'codex', 'gpt');"
    );
    let old = database_bytes(&source.scratch(), 2, &setup);
    let archive = replace_entry(&source.export().unwrap(), HISTORY, old);
    let archive = replace_entry(
        &archive,
        MANIFEST,
        serde_json::to_vec(&json!({
            "format_version": 1,
            "app_version": "0.1.0",
            "exported_at": "2026-12-02T18:00:00Z",
            "sqlite_user_version": 2
        }))
        .unwrap(),
    );

    let target = Fixture::empty();
    let staged = target.stage(&archive).unwrap();
    assert_eq!(staged.manifest().sqlite_user_version, 2);
    target.commit(staged).unwrap();

    let history = target.root.history();
    assert_eq!(user_version(&history), 3);
    let conn = Connection::open(&history).unwrap();
    let id: String = conn
        .query_row("SELECT id FROM ejecuciones", [], |row| row.get(0))
        .unwrap();
    assert_eq!(id, "antigua");
    conn.prepare("SELECT pid FROM asignaciones").unwrap();
}

#[test]
fn export_refuses_secrets_in_configuration_or_history() {
    let source = Fixture::seeded("a", 1);
    let mut providers: serde_json::Value = serde_json::from_str(DEFAULT_PROVIDERS).unwrap();
    let secret = format!("ghp_{}", "A".repeat(24));
    providers["_nota"] = secret.clone().into();
    source.write_config(&providers.to_string(), DEFAULT_POLICY);
    let error = source.export().unwrap_err();
    assert!(matches!(&error, PortableError::Unsafe(name) if name == PROVIDERS));

    source.write_config(DEFAULT_PROVIDERS, DEFAULT_POLICY);
    Connection::open(source.root.history())
        .unwrap()
        .execute("UPDATE ejecuciones SET scratchpad = ?1", [&secret])
        .unwrap();
    let error = source.export().unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, PortableError::Unsafe(_)));
    assert!(message.contains("ejecuciones.scratchpad"), "{message}");
    assert!(!message.contains(&secret));
}

#[test]
fn import_refuses_secrets_in_the_archive() {
    let source = Fixture::seeded("a", 1);
    let archive = source.export().unwrap();
    let setup = format!(
        "{SCHEMA_V1}{SCHEMA_V2}{}
         INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo, scratchpad)
         VALUES ('x', '2026-01-01T00:00:00+00:00', 'codex', 'gpt', 'sk-{}');",
        orq_engine::store::legacy::SCHEMA_V3,
        "b".repeat(20)
    );
    let tainted = database_bytes(&source.scratch(), 3, &setup);
    let archive = replace_entry(&archive, HISTORY, tainted);

    let target = Fixture::seeded("b", 1);
    let before = target.content();
    assert!(matches!(
        target.stage(&archive),
        Err(PortableError::Unsafe(_))
    ));
    assert_eq!(target.content(), before);
}
