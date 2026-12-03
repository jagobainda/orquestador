use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use orq_core::config::{CRITICALITIES, Policy};
use orq_engine::store::legacy::{History, Row};
use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

const STAMP: &str = "0000-00-00T00:00:00+00:00";

#[derive(Deserialize)]
struct Case {
    #[serde(rename = "nombre")]
    name: String,
    args: Vec<String>,
    stdin: Option<String>,
}

#[derive(Deserialize)]
struct Expected {
    #[serde(rename = "nombre")]
    name: String,
    #[serde(rename = "codigo")]
    code: i32,
    stdout: String,
    stderr: String,
}

struct Orq {
    dir: TempDir,
}

impl Orq {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn seeded() -> Self {
        let orq = Self::new();
        orq.apply(serde_json::from_str(&read_fixture("historico.json")).unwrap());
        orq
    }

    fn db(&self) -> PathBuf {
        self.dir.path().join("h.sqlite3")
    }

    fn capacity(&self) -> String {
        fixture("capacidad.json").display().to_string()
    }

    fn apply(&self, operations: Value) -> Vec<i64> {
        let policy: Policy = serde_json::from_str(&read_fixture("politica.json")).unwrap();
        let causes: Vec<&str> = policy
            .escalation
            .causes
            .keys()
            .map(String::as_str)
            .collect();
        let mut history = History::open(&self.db()).unwrap();
        let operations: Vec<(String, Row)> = serde_json::from_value(operations).unwrap();
        let mut assignments = Vec::new();
        for (kind, data) in operations {
            match kind.as_str() {
                "ejecucion" => history.record_execution(&data).map(drop),
                "tarea" => history.record_task(&data, &policy.taxonomy, CRITICALITIES),
                "asignacion" => history
                    .record_assignment(&data)
                    .map(|id| assignments.push(id)),
                "cierre" => history.record_close(&data, &causes),
                "evaluacion" => history.record_evaluation(&data).map(drop),
                other => panic!("operación desconocida {other}"),
            }
            .unwrap();
        }
        assignments
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with(args, None)
    }

    fn run_with(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_orq"))
            .env("ORQ_DATA_DIR", self.dir.path().join("datos"))
            .env(
                "ORQUESTADOR_HISTORICO",
                self.dir.path().join("legado.sqlite3"),
            )
            .arg("--config")
            .arg(fixture("proveedores.json"))
            .arg("--politica")
            .arg(fixture("politica.json"))
            .arg("--db")
            .arg(self.db())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.unwrap_or_default().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn select(&self, task: Value, extra: &[&str]) -> Value {
        let task = task.to_string();
        let capacity = self.capacity();
        let mut args = vec!["seleccionar", "--tarea", &task, "--capacidad", &capacity];
        args.extend(extra);
        self.json(&args)
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("selection")
        .join(name)
}

fn read_fixture(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn without_dates(text: &str) -> String {
    let is_stamp = |candidate: &str| {
        candidate
            .bytes()
            .zip(STAMP.bytes())
            .all(|(byte, mask)| match mask {
                b'0' => byte.is_ascii_digit(),
                mask => byte == mask,
            })
    };
    let mut normalized = String::new();
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        if rest.get(..STAMP.len()).is_some_and(is_stamp) {
            normalized.push_str("<fecha>");
            rest = &rest[STAMP.len()..];
        } else {
            normalized.push(character);
            rest = &rest[character.len_utf8()..];
        }
    }
    normalized
}

fn task(id: &str, role: &str, category: &str, criticality: &str) -> Value {
    json!({"id": id, "rol": role, "categorias": [category], "complejidad": 2, "criticidad": criticality})
}

fn chosen_model(selection: &Value) -> &str {
    selection["elegido"]["modelo"].as_str().unwrap()
}

#[test]
fn reproduces_python_outputs_byte_for_byte() {
    let orq = Orq::seeded();
    let cases: Vec<Case> = serde_json::from_str(&read_fixture("casos.json")).unwrap();
    let expected: Vec<Expected> = serde_json::from_str(&read_fixture("python.json")).unwrap();
    assert_eq!(cases.len(), expected.len());
    let capacity = orq.capacity();
    for (case, expected) in cases.iter().zip(&expected) {
        assert_eq!(case.name, expected.name);
        let args: Vec<String> = case
            .args
            .iter()
            .map(|arg| arg.replace("{capacidad}", &capacity))
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = orq.run_with(&args, case.stdin.as_deref());
        assert_eq!(
            output.status.code(),
            Some(expected.code),
            "{}: {}",
            case.name,
            text(&output.stderr)
        );
        assert_eq!(
            without_dates(&text(&output.stdout)),
            expected.stdout,
            "{}",
            case.name
        );
        assert_eq!(
            without_dates(&text(&output.stderr)),
            expected.stderr,
            "{}",
            case.name
        );
    }
}

#[test]
fn test_fases_completas() {
    let orq = Orq::new();
    orq.apply(json!([["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let mut authors = Vec::new();
    for (index, (id, role, category)) in [
        ("X1", "exploracion", "investigacion"),
        ("P1", "implementacion", "implementacion"),
        ("P2", "implementacion", "implementacion"),
        ("I1", "integracion", "implementacion"),
    ]
    .into_iter()
    .enumerate()
    {
        let selection = orq.select(
            task(id, role, category, "media"),
            &["--ejecucion", "E1", "--registrar"],
        );
        assert!(
            selection["explicacion"]
                .as_str()
                .unwrap()
                .contains("Seleccionado: sim/")
        );
        let model = chosen_model(&selection).to_owned();
        let assignment = index as i64 + 1;
        orq.apply(json!([
            ["asignacion", {"ejecucion_id": "E1", "tarea_id": id, "proveedor": "sim", "modelo": model,
                            "esfuerzo": selection["elegido"]["esfuerzo"], "adaptador": "simulado",
                            "seleccion_id": selection["seleccion_id"]}],
            ["cierre", {"asignacion_id": assignment, "estado": "terminado", "codigo_salida": 0, "duracion_s": 1.5,
                        "metricas": {"cuota": [{"presupuesto": "sim-plan", "delta_pct": 1, "observado": false}]}}],
            ["evaluacion", {"asignacion_id": assignment, "fuente": "objetiva", "confianza": 0.9,
                            "resultado": "exito", "calidad": 0.9, "pruebas_ok": 4, "pruebas_fallidas": 0}]
        ]));
        if role != "exploracion" {
            authors.push(format!("sim/{model}"));
        }
    }
    let integrator = authors.last().unwrap();
    let review = orq.select(
        task("R1", "revision", "revision", "alta"),
        &["--ejecucion", "E1", "--autores", integrator],
    );
    assert_ne!(&format!("sim/{}", chosen_model(&review)), integrator);
    let stats = orq.json(&["stats", "--json"]);
    assert!(
        stats
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["categoria"] == "implementacion" && row["tareas"].as_u64() >= Some(1))
    );
    let history = orq.json(&["historial", "--json"]);
    assert_eq!(history.as_array().unwrap().len(), 4);
    assert!(history.as_array().unwrap().iter().all(|row| {
        row["motivo"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    }));
}

#[test]
fn test_reintento_tras_fallo_sobre_la_misma_tarea() {
    let orq = Orq::new();
    orq.apply(json!([["ejecucion", {"id": "E2", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let failing = task("T", "implementacion", "debugging", "media");
    let first = orq.select(failing.clone(), &["--ejecucion", "E2", "--registrar"]);
    let reference = format!("sim/{}", chosen_model(&first));
    orq.apply(json!([
        ["asignacion", {"ejecucion_id": "E2", "tarea_id": "T", "proveedor": "sim",
                        "modelo": chosen_model(&first), "adaptador": "simulado"}],
        ["cierre", {"asignacion_id": 1, "estado": "fallido", "causa_fallo": "capacidad"}]
    ]));
    let failure = format!("{reference}:capacidad");
    let second = orq.select(
        failing,
        &["--ejecucion", "E2", "--registrar", "--fallo", &failure],
    );
    assert_eq!(second["accion"], "escalar");
    assert_ne!(format!("sim/{}", chosen_model(&second)), reference);
    assert_eq!(second["seleccion_id"], 2);
}

#[test]
fn test_autorizacion_primera_vez_y_baneo_en_cli() {
    let orq = Orq::new();
    let mut exploration = task("T1", "exploracion", "investigacion", "media");
    exploration["descripcion"] = "explorar modulo".into();
    let first = orq.select(exploration.clone(), &[]);
    assert_eq!(first["requiere_autorizacion_usuario"], true);
    assert_eq!(chosen_model(&first), "a");
    assert!(
        first["autorizacion_pendiente"]["pregunta_sugerida"]
            .as_str()
            .unwrap()
            .contains("para exploracion (investigacion): explorar modulo")
    );

    let authorized = orq.json(&[
        "modelo",
        "autorizar",
        "--proveedor",
        "sim",
        "--modelo",
        "a",
        "--motivo",
        "autorizado por usuario",
    ]);
    assert_eq!(authorized["estado"], "autorizado");
    assert_eq!(authorized["version"], "1");
    let second = orq.select(exploration.clone(), &[]);
    assert_eq!(second["requiere_autorizacion_usuario"], false);
    assert_eq!(chosen_model(&second), "a");

    orq.json(&[
        "modelo",
        "banear",
        "--proveedor",
        "sim",
        "--modelo",
        "a",
        "--motivo",
        "no usar",
    ]);
    let third = orq.select(exploration, &[]);
    assert_eq!(chosen_model(&third), "b");
    assert_eq!(third["requiere_autorizacion_usuario"], true);

    let list = orq.json(&["modelo", "listar", "--json"]);
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .any(|row| row["modelo"] == "a" && row["estado"] == "baneado")
    );
    let unbanned = orq.json(&["modelo", "desbanear", "--proveedor", "sim", "--modelo", "a"]);
    assert_eq!(
        unbanned,
        json!({"proveedor": "sim", "modelo": "a", "desbaneados": 1})
    );
}

#[test]
fn test_lanzar_con_asignacion_cierra_y_avisa_huerfanas() {
    let orq = Orq::new();
    let alive = i64::from(std::process::id());
    orq.apply(json!([
        ["ejecucion", {"id": "E3", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}],
        ["tarea", {"ejecucion_id": "E3", "id": "T1", "rol": "implementacion", "categorias": ["implementacion"],
                   "complejidad": 2, "criticidad": "media"}],
        ["tarea", {"ejecucion_id": "E3", "id": "T2", "rol": "implementacion", "categorias": ["implementacion"],
                   "complejidad": 2, "criticidad": "media"}],
        ["asignacion", {"ejecucion_id": "E3", "tarea_id": "T1", "proveedor": "sim", "modelo": "a",
                        "adaptador": "simulado", "pid": alive, "inicio": "2026-11-01T10:00:00+00:00"}],
        ["asignacion", {"ejecucion_id": "E3", "tarea_id": "T2", "proveedor": "sim", "modelo": "a",
                        "adaptador": "simulado", "pid": 999999999, "inicio": "2026-11-01T11:00:00+00:00"}]
    ]));
    let selection = orq.select(
        task("T2", "implementacion", "implementacion", "media"),
        &["--ejecucion", "E3"],
    );
    let warnings = selection["avisos"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("ya no existe"));
    assert!(
        selection["explicacion"]
            .as_str()
            .unwrap()
            .contains("\nAviso: asignación #2")
    );

    let history = orq.run(&["historial"]);
    assert!(
        text(&history.stdout).contains("\n\nAVISO: asignación #2 (E3/T2, sim/a, pid 999999999)")
    );
    let history = orq.json(&["historial", "--json"]);
    assert_eq!(history[0]["proceso_vivo"], false);
    assert_eq!(history[1]["proceso_vivo"], true);
}

#[test]
fn test_excluir_repetible() {
    let orq = Orq::new();
    let excluded = task("T1", "implementacion", "implementacion", "media");
    let repeated = orq.select(
        excluded.clone(),
        &[
            "--excluir",
            "sim/a",
            "--excluir",
            "sim/b",
            "--excluir",
            "sim/c",
        ],
    );
    assert!(repeated["elegido"].is_null());
    assert_eq!(repeated["accion"], "esperar_o_resolver_directamente");
    assert!(
        repeated["candidatos"]
            .as_array()
            .unwrap()
            .iter()
            .all(|candidate| candidate["excluido"] == "descartado por el usuario para esta tarea")
    );
    let comma = orq.select(excluded, &["--excluir", "sim/a,sim/b, sim/c"]);
    assert!(comma["elegido"].is_null());
}

#[test]
fn test_modelo_pendientes_cli() {
    let orq = Orq::new();
    let capacity = orq.capacity();
    let pending = |orq: &Orq| -> Vec<String> {
        orq.json(&["modelo", "pendientes", "--capacidad", &capacity, "--json"])
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["ref"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(pending(&orq), ["sim/a", "sim/b", "sim/c"]);
    orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "a"]);
    assert_eq!(pending(&orq), ["sim/b", "sim/c"]);
}

#[test]
fn pure_queries_never_create_the_history() {
    let orq = Orq::new();
    let capacity = orq.capacity();
    assert_eq!(orq.json(&["stats", "--json"]), json!([]));
    assert_eq!(orq.json(&["historial", "--json"]), json!([]));
    assert_eq!(orq.json(&["modelo", "listar", "--json"]), json!([]));
    assert_eq!(text(&orq.run(&["historial"]).stdout), "(sin datos)\n");
    orq.json(&["modelo", "pendientes", "--capacidad", &capacity, "--json"]);
    orq.select(
        task("T1", "implementacion", "implementacion", "media"),
        &["--ejecucion", "E1"],
    );
    let rejected = orq.run(&[
        "seleccionar",
        "--tarea",
        &task("T1", "implementacion", "implementacion", "media").to_string(),
        "--registrar",
    ]);
    assert_eq!(rejected.status.code(), Some(1));
    assert!(!orq.db().exists());
    assert!(!orq.dir.path().join("datos").exists());

    orq.apply(json!([["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let recorded = orq.select(
        task("T1", "implementacion", "implementacion", "media"),
        &["--ejecucion", "E1", "--registrar"],
    );
    assert_eq!(recorded["seleccion_id"], 1);
}

#[test]
fn stats_reports_operational_only_models() {
    let orq = Orq::seeded();
    orq.apply(json!([
        ["tarea", {"ejecucion_id": "E1", "id": "O1", "rol": "implementacion", "categorias": ["devops", "testing"],
                   "complejidad": 2, "criticidad": "media"}],
        ["asignacion", {"ejecucion_id": "E1", "tarea_id": "O1", "proveedor": "sim", "modelo": "c",
                        "adaptador": "simulado", "inicio": "2026-11-02T10:00:00+00:00"}],
        ["cierre", {"asignacion_id": 10, "estado": "fallido", "causa_fallo": "infraestructura"}],
        ["tarea", {"ejecucion_id": "E1", "id": "O2", "rol": "implementacion", "categorias": ["implementacion"],
                   "complejidad": 2, "criticidad": "media"}],
        ["asignacion", {"ejecucion_id": "E1", "tarea_id": "O2", "proveedor": "sim", "modelo": "a",
                        "version_modelo": "1", "adaptador": "simulado", "inicio": "2026-11-02T11:00:00+00:00"}],
        ["cierre", {"asignacion_id": 11, "estado": "timeout", "causa_fallo": "permisos"}]
    ]));
    let rows = orq.json(&["stats", "--json"]);
    let rows = rows.as_array().unwrap();
    let operational: Vec<&Value> = rows.iter().filter(|row| row["modelo"] == "c").collect();
    assert_eq!(operational.len(), 2);
    assert_eq!(
        *operational[0],
        json!({"proveedor": "sim", "modelo": "c", "version": null, "categoria": "devops", "tareas": 0,
               "n_eff": 0.0, "media": 0.5, "lcb": 0.025, "fiabilidad": null, "duracion_mediana_s": null,
               "cuota_mediana": {}, "complejidad_media": null, "contradicciones": 0, "fuentes": [],
               "fallos_operativos": 1})
    );
    assert_eq!(operational[1]["categoria"], "testing");
    assert!(
        rows.iter()
            .filter(|row| row["modelo"] == "a")
            .all(|row| row["fallos_operativos"] == 1)
    );
    let filtered = orq.json(&["stats", "--categoria", "devops", "--json"]);
    assert_eq!(filtered.as_array().unwrap().len(), 1);
}

#[test]
fn configuration_and_data_root_errors_keep_their_codes() {
    let orq = Orq::new();
    let broken = orq.dir.path().join("roto.json");
    fs::write(
        &broken,
        r#"{"version_esquema": 1, "presupuestos": {}, "proveedores": ["#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_orq"))
        .env("ORQ_DATA_DIR", orq.dir.path().join("datos"))
        .arg("--config")
        .arg(&broken)
        .arg("--politica")
        .arg(fixture("politica.json"))
        .arg("--db")
        .arg(orq.db())
        .arg("stats")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr)
            .starts_with("Configuración no válida:\n  - proveedores.json: JSON no válido")
    );

    let missing = Command::new(env!("CARGO_BIN_EXE_orq"))
        .env("ORQ_DATA_DIR", orq.dir.path().join("datos"))
        .arg("--config")
        .arg(orq.dir.path().join("no-existe.json"))
        .arg("--politica")
        .arg(fixture("politica.json"))
        .arg("--db")
        .arg(orq.db())
        .arg("historial")
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(
        text(&missing.stderr),
        format!(
            "Configuración no válida:\n  - {}: no existe\n",
            orq.dir.path().join("no-existe.json").display()
        )
    );

    let relative = Command::new(env!("CARGO_BIN_EXE_orq"))
        .env("ORQ_DATA_DIR", "datos-relativos")
        .arg("historial")
        .output()
        .unwrap();
    assert_eq!(relative.status.code(), Some(2));
    assert!(text(&relative.stderr).contains("ORQ_DATA_DIR debe ser una ruta absoluta"));
}

#[test]
fn malformed_arguments_fail_without_touching_history() {
    let orq = Orq::new();
    let valid = task("T1", "implementacion", "implementacion", "media").to_string();
    let cases: [(&[&str], i32, &str); 4] = [
        (
            &["seleccionar", "--tarea", &valid, "--fallo", "sin-causa"],
            1,
            "error: --fallo debe tener la forma proveedor/modelo:causa\n",
        ),
        (
            &["seleccionar", "--tarea", "{no es json"],
            1,
            "error: JSON no válido en --tarea: ",
        ),
        (
            &["seleccionar", "--tarea", "[1]"],
            1,
            "error: no se pudo leer --tarea: ",
        ),
        (
            &["modelo", "banear", "--modelo", "a"],
            1,
            "--proveedor y --modelo son obligatorios\n",
        ),
    ];
    for (args, code, stderr) in cases {
        let output = orq.run(args);
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert!(
            text(&output.stderr).starts_with(stderr),
            "{args:?}: {}",
            text(&output.stderr)
        );
    }
    assert!(!orq.db().exists());
}
