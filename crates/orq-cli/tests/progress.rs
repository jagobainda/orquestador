mod support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use orq_engine::store::history::{History, SCHEMA_V1, SCHEMA_V2};
use rusqlite::Connection;
use serde_json::{Value, json};
use support::{fixture, text};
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

    fn db(&self) -> PathBuf {
        self.dir.path().join("h.sqlite3")
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_stdin(args, None)
    }

    fn run_with_stdin(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut command = support::clean_orq_command();
        command
            .current_dir(self.dir.path())
            .env("PATH", self.dir.path())
            .env("TMP", self.temp.path())
            .env("TEMP", self.temp.path())
            .env("TMPDIR", self.temp.path())
            .env("ORQ_DATA_DIR", self.dir.path().join("datos"))
            .arg("--config")
            .arg(fixture("selection", "proveedores.json"))
            .arg("--politica")
            .arg(fixture("selection", "politica.json"))
            .arg("--db")
            .arg(self.db())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        if let Some(body) = stdin {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(body.as_bytes())
                .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(names(self.temp.path()).is_empty());
        output
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(output.status.success(), "{}", text(&output.stderr));
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn record(&self, kind: &str, data: Value) -> Value {
        self.json(&["registrar", kind, "--datos", &data.to_string()])
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn snapshot_bytes(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let bytes = fs::read(entry.path()).unwrap();
            (name, bytes)
        })
        .collect();
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

#[test]
fn progress_prints_exact_json_and_leaves_history_byte_identical() {
    let orq = Orq::new();
    orq.record(
        "ejecucion",
        json!({
            "id": "E1",
            "orquestador_proveedor": "claude",
            "orquestador_modelo": "claude-opus-5-5"
        }),
    );

    let plan = json!({
        "tareas": [
            {"id": "T1", "fase": "pistas", "estado": "terminado"},
            {"id": "T2", "fase": "pistas", "estado": "terminado"},
            {"id": "T3", "fase": "pistas", "estado": "terminado"},
            {"id": "P3", "fase": "pistas", "estado": "en_curso"},
            {"id": "P4", "fase": "pistas", "estado": "en_curso"},
            {"id": "I1", "fase": "pistas", "estado": "pendiente"},
            {"id": "R1", "fase": "pistas", "estado": "pendiente"}
        ]
    });
    let plan_path = orq.dir.path().join("plan.json");
    fs::write(&plan_path, plan.to_string()).unwrap();

    let wal_dir = orq.dir.path().join("wal-check");
    fs::create_dir(&wal_dir).unwrap();
    {
        let writer = Connection::open(orq.db()).unwrap();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        writer
            .execute(
                "INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo) \
                 VALUES ('E2', '2026-12-20T12:00:00+00:00', 'claude', 'claude-opus-5-5')",
                [],
            )
            .unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let src = orq.dir.path().join(format!("h.sqlite3{suffix}"));
            if src.exists() {
                fs::copy(&src, wal_dir.join(format!("h.sqlite3{suffix}"))).unwrap();
            }
        }
    }
    let before = snapshot_bytes(&wal_dir);
    assert!(before.iter().any(|(name, _)| name == "h.sqlite3-wal"));

    let output = support::clean_orq_command()
        .current_dir(orq.dir.path())
        .env("PATH", orq.dir.path())
        .env("TMP", orq.temp.path())
        .env("TEMP", orq.temp.path())
        .env("TMPDIR", orq.temp.path())
        .env("ORQ_DATA_DIR", orq.dir.path().join("datos"))
        .arg("--config")
        .arg(fixture("selection", "proveedores.json"))
        .arg("--politica")
        .arg(fixture("selection", "politica.json"))
        .arg("--db")
        .arg(wal_dir.join("h.sqlite3"))
        .args([
            "progreso",
            "--plan",
            plan_path.to_str().unwrap(),
            "--ejecucion",
            "E1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        concat!(
            "{\n",
            "  \"ejecucion\": \"E1\",\n",
            "  \"porcentaje\": 40,\n",
            "  \"restante_min\": {\n",
            "    \"min\": 35,\n",
            "    \"max\": 70\n",
            "  },\n",
            "  \"terminadas\": 3,\n",
            "  \"total\": 7,\n",
            "  \"en_curso\": [\n",
            "    \"P3\",\n",
            "    \"P4\"\n",
            "  ],\n",
            "  \"texto\": \"**Progreso: ~40 % · quedan ~35-70 min**\\n3 de 7 tareas terminadas · en curso: P3, P4\"\n",
            "}\n"
        )
    );
    assert_eq!(snapshot_bytes(&wal_dir), before);

    let from_stdin = orq.run_with_stdin(
        &["progreso", "--plan", "-", "--ejecucion", "E1"],
        Some(&plan.to_string()),
    );
    assert!(from_stdin.status.success(), "{}", text(&from_stdin.stderr));
    assert_eq!(text(&from_stdin.stdout), text(&output.stdout));
}

#[test]
fn missing_execution_and_missing_history_exit_two_without_creating_files() {
    let orq = Orq::new();
    let missing_db = orq.run(&[
        "progreso",
        "--plan",
        "{\"tareas\":[]}",
        "--ejecucion",
        "E404",
    ]);
    assert_eq!(missing_db.status.code(), Some(2));
    assert_eq!(
        text(&missing_db.stderr),
        "error: no existe la ejecución E404\n"
    );
    assert!(!orq.db().exists());

    drop(History::open(&orq.db()).unwrap());
    let missing_exec = orq.run(&[
        "progreso",
        "--plan",
        "{\"tareas\":[]}",
        "--ejecucion",
        "E404",
    ]);
    assert_eq!(missing_exec.status.code(), Some(2));
    assert_eq!(
        text(&missing_exec.stderr),
        "error: no existe la ejecución E404\n"
    );
}

#[test]
fn malformed_plan_matches_validar_plan_exit_codes_and_messages() {
    let orq = Orq::new();
    orq.record(
        "ejecucion",
        json!({
            "id": "E1",
            "orquestador_proveedor": "claude",
            "orquestador_modelo": "claude-opus-5-5"
        }),
    );

    for bad_plan in [
        "{json roto",
        r#"{"tareas":[{"fase":"pistas"}]}"#,
        r#"{"tareas":[{"id":"T1","solo_lectura":"si"}]}"#,
        r#"{"tareas":123}"#,
    ] {
        let validate = orq.run(&["validar-plan", bad_plan]);
        let progress = orq.run(&["progreso", "--plan", bad_plan, "--ejecucion", "E1"]);
        assert_eq!(progress.status.code(), validate.status.code(), "{bad_plan}");
        assert_eq!(text(&progress.stderr), text(&validate.stderr), "{bad_plan}");
    }
}

#[test]
fn unknown_task_state_is_rejected_by_progress_and_plan_validation() {
    let orq = Orq::new();
    orq.record(
        "ejecucion",
        json!({
            "id": "E1",
            "orquestador_proveedor": "claude",
            "orquestador_modelo": "claude-opus-5-5"
        }),
    );

    for task in [
        json!({"id": "T1", "estado": "terminada"}),
        json!(["T1", "pistas", "terminada", []]),
    ] {
        let plan = json!({"tareas": [task, {"id": "T2", "estado": "terminado"}]}).to_string();
        for output in [
            orq.run(&["progreso", "--plan", &plan, "--ejecucion", "E1"]),
            orq.run(&["validar-plan", &plan]),
        ] {
            assert_eq!(output.status.code(), Some(2), "{}", text(&output.stdout));
            assert!(output.stdout.is_empty());
            assert_eq!(
                text(&output.stderr),
                "error: plan: tarea T1: estado desconocido 'terminada'; estados válidos: 'pendiente', 'lanzado', 'en_curso', 'terminado', 'fallido', 'timeout', 'cancelado'\n"
            );
        }
    }
}

#[test]
fn older_schema_and_pending_journal_match_metrics_errors() {
    let orq = Orq::new();
    let old = Connection::open(orq.db()).unwrap();
    old.execute_batch(SCHEMA_V1).unwrap();
    old.execute_batch(SCHEMA_V2).unwrap();
    old.pragma_update(None, "user_version", 2).unwrap();
    drop(old);

    let outdated = orq.run(&["progreso", "--plan", "{\"tareas\":[]}", "--ejecucion", "E1"]);
    assert_eq!(outdated.status.code(), Some(1));
    assert_eq!(
        text(&outdated.stderr),
        format!(
            "error: {} tiene el esquema 2; mígralo con 'orq historial' y repite\n",
            orq.db().display()
        )
    );
    let version: i64 = Connection::open(orq.db())
        .unwrap()
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);

    let journal = orq.dir.path().join("h.sqlite3-journal");
    fs::write(&journal, b"journal").unwrap();
    let pending = orq.run(&["progreso", "--plan", "{\"tareas\":[]}", "--ejecucion", "E1"]);
    assert_eq!(pending.status.code(), Some(1));
    assert_eq!(
        text(&pending.stderr),
        format!(
            "error: {} tiene una transacción sin terminar en {}; repite cuando termine\n",
            orq.db().display(),
            journal.display()
        )
    );
}

#[test]
fn invalid_complexity_does_not_change_validar_plan_and_help_lists_progreso() {
    let orq = Orq::new();
    let with_invalid = r#"{"tareas":[{"id":"P1","fase":"pistas","estado":"en_curso","archivos":["a.rs"],"complejidad":"invalida"}]}"#;
    let without =
        r#"{"tareas":[{"id":"P1","fase":"pistas","estado":"en_curso","archivos":["a.rs"]}]}"#;
    let left = orq.run(&["validar-plan", with_invalid]);
    let right = orq.run(&["validar-plan", without]);
    assert_eq!(left.status.code(), right.status.code());
    assert_eq!(text(&left.stdout), text(&right.stdout));
    assert_eq!(text(&left.stderr), text(&right.stderr));

    let help = orq.run(&["--help"]);
    assert!(help.status.success());
    assert!(text(&help.stdout).contains("progreso"));
}

#[test]
fn pause_cuts_in_cli_do_not_consume_attempts_or_operational_failures() {
    let orq = Orq::new();
    let capacity = fixture("selection", "capacidad.json");
    let capacity = capacity.to_str().unwrap();
    orq.record(
        "ejecucion",
        json!({
            "id": "E-pausa",
            "orquestador_proveedor": "sim",
            "orquestador_modelo": "a"
        }),
    );
    let task = |id: &str| {
        json!({
            "id": id,
            "rol": "implementacion",
            "categorias": ["implementacion"],
            "complejidad": 3,
            "criticidad": "media"
        })
    };
    let record_attempt = |task_id: &str, close: Value| {
        let assignment = orq.record(
            "asignacion",
            json!({
                "ejecucion_id": "E-pausa",
                "tarea_id": task_id,
                "proveedor": "sim",
                "modelo": "a",
                "adaptador": "simulado"
            }),
        );
        let mut close = close.as_object().unwrap().clone();
        close.insert("asignacion_id".into(), assignment["asignacion_id"].clone());
        orq.record("cierre", Value::Object(close));
    };
    for task_id in ["T-pausa", "T-reintento", "T-normal", "T-fallido-pausa"] {
        let mut row = task(task_id);
        row.as_object_mut()
            .unwrap()
            .insert("ejecucion_id".into(), "E-pausa".into());
        orq.record("tarea", row);
    }

    for _ in 0..3 {
        record_attempt(
            "T-pausa",
            json!({
                "estado": "cancelado",
                "causa_fallo": "infraestructura",
                "aviso": "pausa",
                "duracion_s": 120
            }),
        );
    }
    record_attempt(
        "T-pausa",
        json!({
            "estado": "fallido",
            "causa_fallo": "infraestructura",
            "duracion_s": 60
        }),
    );
    let selected = orq.json(&[
        "seleccionar",
        "--tarea",
        &task("T-pausa").to_string(),
        "--capacidad",
        capacity,
        "--ejecucion",
        "E-pausa",
        "--fallo",
        "sim/a:infraestructura",
    ]);
    assert_eq!(selected["accion"], "reintentar_tras_corregir_entorno");
    assert_eq!(selected["elegido"]["modelo"], "a");
    assert_eq!(orq.json(&["stats", "--json"])[0]["fallos_operativos"], 1);

    record_attempt(
        "T-reintento",
        json!({
            "estado": "cancelado",
            "causa_fallo": "implementacion",
            "aviso": "pausa",
            "duracion_s": 120
        }),
    );
    record_attempt(
        "T-reintento",
        json!({
            "estado": "fallido",
            "causa_fallo": "implementacion",
            "duracion_s": 60
        }),
    );
    let retry_same = orq.json(&[
        "seleccionar",
        "--tarea",
        &task("T-reintento").to_string(),
        "--capacidad",
        capacity,
        "--ejecucion",
        "E-pausa",
        "--fallo",
        "sim/a:implementacion",
    ]);
    assert_eq!(retry_same["accion"], "correccion_mismo_trabajador");
    assert_eq!(retry_same["elegido"]["modelo"], "a");

    for close in [
        json!({
            "estado": "cancelado",
            "causa_fallo": "infraestructura",
            "duracion_s": 120
        }),
        json!({
            "estado": "cancelado",
            "causa_fallo": "infraestructura",
            "aviso": "cuota",
            "duracion_s": 120
        }),
        json!({
            "estado": "cancelado",
            "causa_fallo": "infraestructura",
            "metricas": {"aviso": 123},
            "duracion_s": 120
        }),
    ] {
        record_attempt("T-normal", close);
    }
    let stopped = orq.json(&[
        "seleccionar",
        "--tarea",
        &task("T-normal").to_string(),
        "--capacidad",
        capacity,
        "--ejecucion",
        "E-pausa",
        "--fallo",
        "sim/a:infraestructura",
    ]);
    assert_eq!(stopped["accion"], "detener");
    assert!(
        stopped["motivo"]
            .as_str()
            .unwrap()
            .starts_with("3 intentos:")
    );
    let stats = orq.json(&["stats", "--json"]);
    assert_eq!(stats[0]["fallos_operativos"], 4);

    record_attempt(
        "T-fallido-pausa",
        json!({
            "estado": "fallido",
            "causa_fallo": "implementacion",
            "aviso": "pausa",
            "duracion_s": 60
        }),
    );
    record_attempt(
        "T-fallido-pausa",
        json!({
            "estado": "fallido",
            "causa_fallo": "implementacion",
            "duracion_s": 60
        }),
    );
    let escalated = orq.json(&[
        "seleccionar",
        "--tarea",
        &task("T-fallido-pausa").to_string(),
        "--capacidad",
        capacity,
        "--ejecucion",
        "E-pausa",
        "--fallo",
        "sim/a:implementacion",
    ]);
    assert_eq!(escalated["accion"], "escalar");
    assert_ne!(escalated["elegido"]["modelo"], "a");
}
