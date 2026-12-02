mod malicious;
mod recovery;
mod roundtrip;

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use orq_engine::providers::REGISTRY;
use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::legacy::History;
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_engine::store::portable::{
    PortableError, StagedImport, commit_import, export, stage_import,
};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value as Json;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const TABLES: [&str; 6] = [
    "ejecuciones",
    "tareas",
    "selecciones",
    "asignaciones",
    "evaluaciones",
    "autorizaciones_modelos",
];
const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
const MANIFEST: &str = "manifest.json";

struct Fixture {
    dir: TempDir,
    root: DataRoot,
}

impl Fixture {
    fn empty() -> Self {
        let dir = TempDir::new().unwrap();
        let root = DataRoot::resolve(&PathEnv {
            data_dir: Some(dir.path().join("datos").into()),
            ..PathEnv::default()
        })
        .unwrap();
        Self { dir, root }
    }

    fn seeded(label: &str, runs: usize) -> Self {
        let fixture = Self::empty();
        fixture.write_config(DEFAULT_PROVIDERS, DEFAULT_POLICY);
        seed(&fixture.root.history(), label, runs);
        fixture
    }

    fn write_config(&self, providers: &str, policy: &str) {
        fs::create_dir_all(self.root.path()).unwrap();
        fs::write(self.root.providers(), providers).unwrap();
        fs::write(self.root.policy(), policy).unwrap();
    }

    fn scratch(&self) -> PathBuf {
        self.dir.path().join("trabajo")
    }

    fn export(&self) -> Result<Vec<u8>, PortableError> {
        let lock = self.root.lock_exclusive().unwrap();
        export(&lock, &self.root, &REGISTRY.validation())
    }

    fn stage(&self, archive: &[u8]) -> Result<StagedImport, PortableError> {
        let lock = self.root.lock_shared().unwrap();
        stage_import(&lock, &self.root, archive, &REGISTRY.validation())
    }

    fn commit(&self, staged: StagedImport) -> Result<PathBuf, PortableError> {
        let lock = self.root.lock_exclusive().unwrap();
        commit_import(&lock, &self.root, staged)
    }

    fn import(&self, archive: &[u8]) -> Result<PathBuf, PortableError> {
        let staged = self.stage(archive)?;
        self.commit(staged)
    }

    fn content(&self) -> Content {
        Content::of(self.root.path())
    }

    fn generations(&self) -> Vec<PathBuf> {
        match fs::read_dir(self.root.backups()) {
            Ok(entries) => entries
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.is_dir())
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Content {
    providers: Vec<u8>,
    policy: Vec<u8>,
    history: Vec<Vec<Vec<Value>>>,
}

impl Content {
    fn of(dir: &Path) -> Self {
        Self {
            providers: fs::read(dir.join(PROVIDERS)).unwrap(),
            policy: fs::read(dir.join(POLICY)).unwrap(),
            history: dump(&dir.join(HISTORY)),
        }
    }
}

fn seed(path: &Path, label: &str, runs: usize) {
    drop(History::open(path).unwrap());
    let mut conn = Connection::open(path).unwrap();
    for index in 0..runs {
        insert_run(&mut conn, &format!("{label}-{index}"));
    }
}

fn insert_run(conn: &mut Connection, id: &str) {
    let transaction = conn.transaction().unwrap();
    transaction
        .execute(
            "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo)
             VALUES (?1, '2026-12-02T18:00:00+00:00', 'claude', 'claude-opus-5-5')",
            [id],
        )
        .unwrap();
    transaction
        .execute(
            "INSERT INTO tareas (ejecucion_id, id, rol, categorias, complejidad, criticidad)
             VALUES (?1, 'T1', 'implementacion', '[\"implementacion\"]', 3, 'media')",
            [id],
        )
        .unwrap();
    transaction.commit().unwrap();
}

fn dump(path: &Path) -> Vec<Vec<Vec<Value>>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    TABLES
        .iter()
        .map(|table| {
            let mut statement = conn
                .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
                .unwrap();
            let columns = statement.column_count();
            statement
                .query_map([], |row| (0..columns).map(|index| row.get(index)).collect())
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        })
        .collect()
}

fn user_version(path: &Path) -> i64 {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn entries(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(Cursor::new(archive)).unwrap();
    (0..zip.len())
        .map(|index| {
            let mut entry = zip.by_index(index).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (entry.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

fn entry(archive: &[u8], name: &str) -> Vec<u8> {
    entries(archive)
        .into_iter()
        .find(|(entry, _)| entry == name)
        .unwrap()
        .1
}

fn build(entries: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(method);
    for (name, bytes) in entries {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn rebuild(archive: &[u8], change: impl FnOnce(&mut Vec<(String, Vec<u8>)>)) -> Vec<u8> {
    let mut list = entries(archive);
    change(&mut list);
    let borrowed: Vec<(&str, &[u8])> = list
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    build(&borrowed, CompressionMethod::Deflated)
}

fn replace_entry(archive: &[u8], name: &str, bytes: Vec<u8>) -> Vec<u8> {
    rebuild(archive, |list| {
        list.iter_mut().find(|(entry, _)| entry == name).unwrap().1 = bytes;
    })
}

fn manifest(archive: &[u8]) -> Json {
    serde_json::from_slice(&entry(archive, MANIFEST)).unwrap()
}

fn database_bytes(dir: &Path, version: i64, setup: &str) -> Vec<u8> {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("v{version}-{}.sqlite3", setup.len()));
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(setup).unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
    drop(conn);
    fs::read(path).unwrap()
}

fn invalid(result: Result<impl std::fmt::Debug, PortableError>) -> String {
    match result {
        Err(PortableError::Invalid(message)) => message,
        other => panic!("se esperaba Invalid: {other:?}"),
    }
}
