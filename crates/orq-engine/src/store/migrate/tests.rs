use std::fs;

use rusqlite::Connection;
use tempfile::TempDir;

use super::{Sources, import_legacy};
use crate::providers::REGISTRY;
use crate::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use crate::store::legacy::{SCHEMA_V1, SCHEMA_V2, SCHEMA_V3};
use crate::store::paths::{DataRoot, PathEnv};

struct Fixture {
    dir: TempDir,
    sources: Sources,
    root: DataRoot,
}

fn fixture(version: u8) -> Fixture {
    let dir = TempDir::new().unwrap();
    let skill = dir.path().join("skill");
    fs::create_dir(&skill).unwrap();
    fs::write(skill.join("proveedores.json"), DEFAULT_PROVIDERS).unwrap();
    fs::write(skill.join("politica.json"), DEFAULT_POLICY).unwrap();
    let history = dir.path().join("legado.sqlite3");
    let conn = Connection::open(&history).unwrap();
    for step in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3]
        .into_iter()
        .take(usize::from(version))
    {
        conn.execute_batch(step).unwrap();
    }
    conn.pragma_update(None, "user_version", version).unwrap();
    conn.execute(
        "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
         VALUES ('antigua', '2026-11-20T10:00:00+00:00', 'claude', 'opus')",
        [],
    )
    .unwrap();
    drop(conn);
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(dir.path().join("datos").into()),
        ..PathEnv::default()
    })
    .unwrap();
    Fixture {
        sources: Sources {
            skill,
            clones: Vec::new(),
            history,
        },
        root,
        dir,
    }
}

#[test]
fn older_schemas_are_migrated_in_staging_without_touching_the_source() {
    for version in [1, 2] {
        let fixture = fixture(version);
        let source = fs::read(&fixture.sources.history).unwrap();

        let lock = fixture.root.lock_exclusive().unwrap();
        let migration = import_legacy(
            &lock,
            &fixture.root,
            &fixture.sources,
            false,
            &REGISTRY.validation(),
        )
        .unwrap();

        assert!(migration.changed);
        assert_eq!(
            migration.warnings,
            [format!("histórico migrado del esquema {version} al 3")]
        );
        assert_eq!(fs::read(&fixture.sources.history).unwrap(), source);
        let names: Vec<String> = fs::read_dir(fixture.dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.iter().any(|name| name.starts_with("legado.sqlite3-")),
            "{names:?}"
        );
        let conn = Connection::open(fixture.root.history()).unwrap();
        let schema: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(schema, 3);
        conn.prepare("SELECT pid FROM asignaciones").unwrap();
        conn.prepare("SELECT estado FROM autorizaciones_modelos")
            .unwrap();
        let id: String = conn
            .query_row("SELECT id FROM ejecuciones", [], |row| row.get(0))
            .unwrap();
        assert_eq!(id, "antigua");
    }
}
