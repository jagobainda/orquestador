mod recovery;

use std::fs;
use std::path::{Path, PathBuf};

use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::history::History;
use orq_engine::store::paths::{DataFiles, DataRoot, PathEnv};
use orq_engine::store::portable::{PortableError, replace};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;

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

struct Fixture {
    _dir: TempDir,
    root: DataRoot,
}

impl Fixture {
    fn seeded(label: &str, runs: usize) -> Self {
        let dir = TempDir::new().unwrap();
        let root = DataRoot::resolve(&PathEnv {
            data_dir: Some(dir.path().join("datos").into()),
            ..PathEnv::default()
        })
        .unwrap();
        let fixture = Self { _dir: dir, root };
        fixture.write_config(DEFAULT_PROVIDERS, DEFAULT_POLICY);
        seed(&fixture.root.history(), label, runs);
        fixture
    }

    fn write_config(&self, providers: &str, policy: &str) {
        fs::create_dir_all(self.root.path()).unwrap();
        fs::write(self.root.providers(), providers).unwrap();
        fs::write(self.root.policy(), policy).unwrap();
    }

    fn files(&self) -> DataFiles {
        DataFiles {
            providers: self.root.providers(),
            policy: self.root.policy(),
            history: self.root.history(),
        }
    }

    fn replace_with(&self, source: &Fixture) -> Result<PathBuf, PortableError> {
        let lock = self.root.lock_exclusive().unwrap();
        replace(&lock, &self.root, &source.files())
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

fn invalid(result: Result<impl std::fmt::Debug, PortableError>) -> String {
    match result {
        Err(PortableError::Invalid(message)) => message,
        other => panic!("se esperaba Invalid: {other:?}"),
    }
}
