use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use orq_engine::store::legacy::{History, SCHEMA_V1, SCHEMA_V2};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Orq {
    dir: TempDir,
    temp: TempDir,
}

impl Orq {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            temp: tempfile::tempdir().unwrap(),
        }
    }

    fn seeded() -> Self {
        let orq = Self::new();
        drop(History::open(&orq.db()).unwrap());
        let legacy_writer = orq.connection();
        legacy_writer
            .pragma_update(None, "foreign_keys", "OFF")
            .unwrap();
        legacy_writer
            .execute_batch(&fs::read_to_string(fixture("metrics", "historico.sql")).unwrap())
            .unwrap();
        drop(legacy_writer);
        orq
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("h.sqlite3")
    }

    fn connection(&self) -> Connection {
        Connection::open(self.db()).unwrap()
    }

    fn files(&self) -> Vec<String> {
        names(self.dir.path())
    }

    fn pending_wal_copy(&self) -> PathBuf {
        let writer = self.connection();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        writer
            .execute(
                "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
                 VALUES ('E4', '2026-12-14T00:00:00+00:00', 'sim', 'a')",
                [],
            )
            .unwrap();
        let pending = self.dir.path().join("pendiente");
        fs::create_dir(&pending).unwrap();
        for name in ["h.sqlite3", "h.sqlite3-wal"] {
            fs::copy(self.dir.path().join(name), pending.join(name)).unwrap();
        }
        drop(writer);
        assert!(fs::metadata(pending.join("h.sqlite3-wal")).unwrap().len() > 0);
        assert_eq!(names(&pending), ["h.sqlite3", "h.sqlite3-wal"]);
        pending
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_from(self.dir.path(), &self.db(), args)
    }

    fn run_from(&self, cwd: &Path, db: &Path, args: &[&str]) -> Output {
        let output = Command::new(env!("CARGO_BIN_EXE_orq"))
            .current_dir(cwd)
            .env("TMP", self.temp.path())
            .env("TEMP", self.temp.path())
            .env("TMPDIR", self.temp.path())
            .env("ORQ_DATA_DIR", self.dir.path().join("datos"))
            .env(
                "ORQUESTADOR_HISTORICO",
                self.dir.path().join("legado.sqlite3"),
            )
            .arg("--config")
            .arg(fixture("selection", "proveedores.json"))
            .arg("--politica")
            .arg(fixture("selection", "politica.json"))
            .arg("--db")
            .arg(db)
            .arg("metricas")
            .args(args)
            .output()
            .unwrap();
        assert!(names(self.temp.path()).is_empty());
        output
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(&[args, &["--json"]].concat());
        assert!(output.status.success(), "{}", text(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn execution_ids(&self, args: &[&str]) -> Vec<String> {
        ids(&self.run(&[args, &["--json"]].concat()))
    }
}

fn ids(output: &Output) -> Vec<String> {
    assert!(output.status.success(), "{}", text(&output.stderr));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    report["ejecuciones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|execution| execution["id"].as_str().unwrap().to_owned())
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn fixture(folder: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(folder)
        .join(name)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn metrics_group_assignments_by_execution_and_role() {
    let orq = Orq::seeded();
    let before = orq.files();

    let output = orq.run(&["--json"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let expected: Value =
        serde_json::from_str(&fs::read_to_string(fixture("metrics", "completo.json")).unwrap())
            .unwrap();
    assert_eq!(
        text(&output.stdout),
        format!("{}\n", serde_json::to_string_pretty(&expected).unwrap())
    );

    let table = orq.run(&[]);
    assert!(table.status.success(), "{}", text(&table.stderr));
    assert_eq!(
        text(&table.stdout),
        fs::read_to_string(fixture("metrics", "tabla.txt")).unwrap()
    );
    assert_eq!(orq.files(), before);
}

#[test]
fn filters_use_inclusive_utc_days_and_combine() {
    let orq = Orq::seeded();
    assert_eq!(orq.execution_ids(&["--hasta", "2026-12-12"]), ["E1", "E2"]);
    assert_eq!(orq.execution_ids(&["--desde", "2026-12-13"]), ["E3"]);
    assert_eq!(
        orq.execution_ids(&["--desde", "2026-12-02", "--hasta", "2026-12-12"]),
        ["E2"]
    );
    assert_eq!(
        orq.execution_ids(&["--desde", "2026-12-01", "--ejecucion", "E2"]),
        ["E2"]
    );
    let filtered = orq.json(&["--desde", "2026-12-13", "--ejecucion", "E1"]);
    assert_eq!(
        filtered["filtro"],
        json!({"desde": "2026-12-13", "hasta": null, "ejecucion": "E1"})
    );
    assert_eq!(filtered["ejecuciones"], json!([]));
    assert_eq!(filtered["total"]["ejecuciones"], 0);
    assert_eq!(
        text(&orq.run(&["--ejecucion", "E9"]).stdout),
        "(sin datos)\n"
    );
}

#[test]
fn invalid_days_are_usage_errors() {
    let orq = Orq::seeded();
    for (args, message) in [
        (
            ["--desde", "2026-2-01"],
            "error: --desde debe ser un día AAAA-MM-DD válido; se recibió '2026-2-01'\n",
        ),
        (
            ["--hasta", "2026-02-30"],
            "error: --hasta debe ser un día AAAA-MM-DD válido; se recibió '2026-02-30'\n",
        ),
        (
            ["--desde", "+10000-01-01"],
            "error: --desde debe ser un día AAAA-MM-DD válido; se recibió '+10000-01-01'\n",
        ),
        (
            ["--hasta", "-2026-01-01"],
            "error: --hasta debe ser un día AAAA-MM-DD válido; se recibió '-2026-01-01'\n",
        ),
    ] {
        let output = orq.run(&[&format!("{}={}", args[0], args[1])]);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stderr), message);
    }
    assert_eq!(
        orq.execution_ids(&["--desde", "2024-02-29", "--hasta", "2026-12-01"]),
        ["E1"]
    );
    let reversed = orq.run(&["--desde", "2026-12-13", "--hasta", "2026-12-12"]);
    assert_eq!(reversed.status.code(), Some(2));
    assert_eq!(
        text(&reversed.stderr),
        "error: --desde 2026-12-13 es posterior a --hasta 2026-12-12\n"
    );
}

#[test]
fn a_missing_or_empty_history_reports_zeros_without_creating_files() {
    let orq = Orq::new();
    let empty = orq.json(&[]);
    assert_eq!(empty["ejecuciones"], json!([]));
    assert_eq!(
        empty["total"],
        json!({
            "ejecuciones": 0, "ejecuciones_con_asignaciones": 0, "ejecuciones_con_integrador": 0,
            "asignaciones": 0,
            "por_rol": {"exploracion": 0, "implementacion": 0, "integracion": 0, "revision": 0},
            "revisiones_por_implementacion": null, "duracion_s": 0.0,
            "estados": {"lanzado": 0, "terminado": 0, "fallido": 0, "timeout": 0, "cancelado": 0},
            "fallos": 0, "fallos_por_causa": {},
            "revisiones": {"evaluadas": 0, "con_problemas": 0},
            "usuario": {"evaluaciones": 0, "correcciones": 0, "intervenciones_humanas": 0}
        })
    );
    assert_eq!(text(&orq.run(&[]).stdout), "(sin datos)\n");
    assert!(orq.files().is_empty());

    drop(orq.connection());
    assert_eq!(orq.json(&[])["ejecuciones"], json!([]));
    assert_eq!(orq.files(), ["h.sqlite3"]);
}

#[test]
fn a_pending_wal_without_shm_is_read_from_a_copy() {
    let orq = Orq::seeded();
    let pending = orq.pending_wal_copy();
    let wal = fs::read(pending.join("h.sqlite3-wal")).unwrap();

    let output = orq.run_from(orq.dir.path(), &pending.join("h.sqlite3"), &["--json"]);
    assert_eq!(ids(&output), ["E1", "E2", "E3", "E4"]);
    assert_eq!(names(&pending), ["h.sqlite3", "h.sqlite3-wal"]);
    assert_eq!(fs::read(pending.join("h.sqlite3-wal")).unwrap(), wal);
}

#[test]
fn a_relative_db_resolves_against_the_working_directory() {
    let orq = Orq::seeded();
    orq.pending_wal_copy();
    orq.connection()
        .execute("DELETE FROM ejecuciones WHERE id = 'E4'", [])
        .unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::write(elsewhere.path().join("h.sqlite3"), b"").unwrap();

    let output = orq.run_from(orq.dir.path(), Path::new("h.sqlite3"), &["--json"]);
    assert_eq!(ids(&output), ["E1", "E2", "E3"]);
    let pending = Path::new("pendiente").join("h.sqlite3");
    let output = orq.run_from(orq.dir.path(), &pending, &["--json"]);
    assert_eq!(ids(&output), ["E1", "E2", "E3", "E4"]);
    let output = orq.run_from(elsewhere.path(), Path::new("h.sqlite3"), &["--json"]);
    assert_eq!(ids(&output), Vec::<String>::new());
}

#[test]
fn a_pending_journal_asks_to_retry_without_copying() {
    let orq = Orq::seeded();
    let journal = orq.dir.path().join("h.sqlite3-journal");
    fs::write(&journal, b"journal sin terminar").unwrap();
    let before = orq.files();

    let output = orq.run(&["--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        format!(
            "error: {} tiene una transacción sin terminar en {}; repite cuando termine\n",
            orq.db().display(),
            journal.display()
        )
    );
    assert_eq!(orq.files(), before);
}

#[test]
fn other_io_errors_keep_their_cause_instead_of_asking_to_retry() {
    let orq = Orq::new();
    let folder = orq.dir.path().join("carpeta");
    fs::create_dir(&folder).unwrap();

    let output = orq.run_from(orq.dir.path(), &folder, &["--json"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with("error: no se pudo preparar el histórico: "),
        "{stderr}"
    );
    assert!(!stderr.contains("repite"), "{stderr}");
}

#[cfg(windows)]
#[test]
fn a_live_writer_asks_to_retry_without_touching_the_history() {
    let orq = Orq::seeded();
    let writer = orq.connection();
    writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
    writer
        .execute(
            "UPDATE ejecuciones SET estado = 'cerrada' WHERE id = 'E3'",
            [],
        )
        .unwrap();
    let before = orq.files();

    let output = orq.run(&["--json"]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(&format!(
            "error: {} se está escribiendo y no se pudo copiar de forma coherente (",
            orq.db().display()
        )),
        "{stderr}"
    );
    assert!(stderr.ends_with("; repite cuando termine\n"), "{stderr}");
    assert_eq!(orq.files(), before);
}

#[test]
fn older_and_newer_schemas_are_refused_without_migration() {
    let orq = Orq::new();
    let old = orq.connection();
    old.execute_batch(SCHEMA_V1).unwrap();
    old.execute_batch(SCHEMA_V2).unwrap();
    old.pragma_update(None, "user_version", 2).unwrap();
    drop(old);

    let outdated = orq.run(&[]);
    assert_eq!(outdated.status.code(), Some(1));
    assert_eq!(
        text(&outdated.stderr),
        format!(
            "error: {} tiene el esquema 2; mígralo con 'orq historial', o con 'orq migrar' si es el histórico de la skill anterior, y repite\n",
            orq.db().display()
        )
    );
    let version: i64 = orq
        .connection()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);

    orq.connection()
        .pragma_update(None, "user_version", 4)
        .unwrap();
    let newer = orq.run(&[]);
    assert_eq!(newer.status.code(), Some(2));
    assert!(text(&newer.stderr).contains("esquema 4, más nuevo"));
    assert_eq!(orq.files(), ["h.sqlite3"]);
}
