mod support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use orq_core::config::{CRITICALITIES, Policy};
use orq_engine::commands::{context::CommandContext, record::record_assignment};
use orq_engine::providers::REGISTRY;
use orq_engine::store::history::{History, Row};
use orq_engine::store::paths::{DataRoot, Overrides, PathEnv};
use serde::Deserialize;
use serde_json::{Value, json};
use support::text;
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
                "evaluacion" => history.record_evaluation(&data, None).map(drop),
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
        self.run_with_config(&fixture("proveedores.json"), args, stdin)
    }

    fn run_with_config(&self, config: &Path, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = support::clean_orq_command()
            .env("PATH", self.dir.path())
            .env("ORQ_DATA_DIR", self.dir.path().join("datos"))
            .arg("--config")
            .arg(config)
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
        self.json_with_config(&fixture("proveedores.json"), args)
    }

    fn json_with_config(&self, config: &Path, args: &[&str]) -> Value {
        let output = self.run_with_config(config, args, None);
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
    support::fixture("selection", name)
}

fn read_fixture(name: &str) -> String {
    fs::read_to_string(fixture(name)).unwrap()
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
fn seleccionar_warns_about_unstarted_windows_of_the_chosen_budget() {
    let orq = Orq::new();
    let path = orq.dir.path().join("capacidad.json");
    let mut capacity: Value = serde_json::from_str(&read_fixture("capacidad.json")).unwrap();
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let select = |capacity: &Value| {
        fs::write(&path, serde_json::to_vec(capacity).unwrap()).unwrap();
        orq.json(&[
            "seleccionar",
            "--tarea",
            &task,
            "--capacidad",
            path.to_str().unwrap(),
        ])
    };
    capacity["presupuestos"]["sim-plan"]["ventanas"] = json!([
        {"id": "3p-5h", "restante_pct": 100, "reset": null},
        {"id": "3p-weekly", "restante_pct": 90, "reset": "2030-01-01T00:00:00Z"},
    ]);
    capacity["presupuestos"]["otro-plan"] = json!({
        "ventanas": [{"id": "otro-medidor", "sin_empezar": true}],
    });
    let baseline = select(&capacity);
    assert_eq!(baseline["accion"], "delegar");
    assert!(baseline.get("avisos").is_none());

    capacity["presupuestos"]["sim-plan"]["ventanas"][0]["sin_empezar"] = true.into();
    let mut warned = select(&capacity);
    let aviso = "el presupuesto sim-plan tiene una ventana sin empezar en el medidor 3p-5h";
    assert_eq!(warned["avisos"], json!([aviso]));
    assert_eq!(
        warned["explicacion"],
        format!(
            "{}\nAviso: {aviso}",
            baseline["explicacion"].as_str().unwrap()
        )
    );
    warned.as_object_mut().unwrap().remove("avisos");
    warned["explicacion"] = baseline["explicacion"].clone();
    assert_eq!(warned, baseline);
}

#[test]
fn selection_outputs_match_golden_bytes() {
    let orq = Orq::seeded();
    let cases: Vec<Case> = serde_json::from_str(&read_fixture("casos.json")).unwrap();
    let expected: Vec<Expected> = serde_json::from_str(&read_fixture("esperado.json")).unwrap();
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
            without_dates(text(&output.stdout)),
            expected.stdout,
            "{}",
            case.name
        );
        assert_eq!(
            without_dates(text(&output.stderr)),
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
    let scored: Vec<&Value> = rows.iter().filter(|row| row["modelo"] == "a").collect();
    assert!(!scored.is_empty());
    assert!(scored.iter().all(|row| row["fallos_operativos"] == 1));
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
    let output = support::clean_orq_command()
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

    let missing = support::clean_orq_command()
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

    let relative = support::clean_orq_command()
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

#[test]
fn configured_claude_tier_is_queried_without_opening_history() {
    let orq = Orq::new();
    let config = orq.dir.path().join("proveedores.json");
    fs::write(&config, orq_engine::store::config::DEFAULT_PROVIDERS).unwrap();
    fs::create_dir(orq.db()).unwrap();
    for (provider, model, expected) in [
        ("antigravity", "gemini-4-neon", Some("opus")),
        ("antigravity", "gemini-4-hydrogen", Some("haiku")),
        ("antigravity", "claude-sonnet-5-5", Some("sonnet")),
        ("codex", "gpt-6.2-astra", Some("fable")),
        ("claude", "claude-opus-5-5", None),
        ("codex", "gpt-6.1-terra", None),
    ] {
        let output = orq.run_with_config(
            &config,
            &[
                "modelo",
                "equivalente",
                "--proveedor",
                provider,
                "--modelo",
                model,
            ],
            None,
        );
        assert!(output.status.success(), "{}", text(&output.stderr));
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            result,
            json!({"proveedor": provider, "modelo": model, "equivalente_claude": expected})
        );
    }
    for (provider, model, reason) in [
        ("nadie", "gpt-6.2-astra", "proveedor desconocido: nadie"),
        ("codex", "ninguno", "modelo desconocido en codex: ninguno"),
    ] {
        let output = orq.run_with_config(
            &config,
            &[
                "modelo",
                "equivalente",
                "--proveedor",
                provider,
                "--modelo",
                model,
            ],
            None,
        );
        assert_eq!(output.status.code(), Some(2));
        assert!(text(&output.stderr).contains(reason));
    }
}

#[test]
fn closes_only_the_unique_launched_assignment_for_the_task_and_provider() {
    let orq = Orq::new();
    for execution in ["E1", "E2"] {
        let mut task = task("T1", "implementacion", "implementacion", "media");
        task["ejecucion_id"] = execution.into();
        orq.apply(json!([
            ["ejecucion", {"id": execution, "orquestador_proveedor": "sim", "orquestador_modelo": "a"}],
            ["tarea", task]
        ]));
    }
    let assignment = |execution, provider| {
        json!([
            ["asignacion", {"ejecucion_id": execution, "tarea_id": "T1", "proveedor": provider,
                            "modelo": "a", "adaptador": "simulado", "inicio": "2026-01-01T00:00:00+00:00"}]
        ])
    };
    let close = r#"{"tarea_id":"T1","proveedor":"sim","estado":"terminado","duracion_s":1.5}"#;
    let rejected = |data: &str, message: &str| {
        let output = orq.run(&["registrar", "cierre", "--datos", data]);
        assert_eq!(output.status.code(), Some(2));
        assert!(
            text(&output.stderr).contains(message),
            "{}",
            text(&output.stderr)
        );
    };
    rejected(
        close,
        "no hay ninguna asignación en estado lanzado para la tarea 'T1' y el proveedor 'sim'",
    );
    orq.apply(assignment("E1", "otro"));
    orq.apply(assignment("E2", "sim"));
    rejected(
        r#"{"asignacion_id":2,"tarea_id":"T1","proveedor":"sim","estado":"terminado"}"#,
        "asignacion_id o tarea_id y proveedor",
    );
    assert_eq!(
        orq.json(&["registrar", "cierre", "--datos", close]),
        json!({"ok": true})
    );
    let rows = orq.json(&["historial", "--json"]);
    let rows = rows.as_array().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["id"] == 2 && row["estado"] == "terminado")
    );
    let db = rusqlite::Connection::open(orq.db()).unwrap();
    let duration: f64 = db
        .query_row(
            "SELECT duracion_s FROM asignaciones WHERE id=2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(duration, 1.5);
    drop(db);
    assert!(
        rows.iter()
            .any(|row| row["id"] == 1 && row["estado"] == "lanzado")
    );
    rejected(close, "no hay ninguna asignación");
    orq.apply(assignment("E1", "sim"));
    orq.apply(assignment("E2", "sim"));
    rejected(
        close,
        "hay varias asignaciones en estado lanzado para la tarea 'T1' y el proveedor 'sim'",
    );
}

#[test]
fn explicit_close_merges_warning_into_explicit_metrics_and_checks_it() {
    let orq = Orq::new();
    let mut task = task("T1", "implementacion", "implementacion", "media");
    task["ejecucion_id"] = "E1".into();
    orq.apply(json!([
        ["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}],
        ["tarea", task],
        ["asignacion", {"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim",
                        "modelo": "a", "adaptador": "simulado"}]
    ]));
    let close = |data: Value| orq.run(&["registrar", "cierre", "--datos", &data.to_string()]);
    let secret = format!("sk-{}", "a".repeat(20));
    for (key, value) in [("aviso", json!(secret)), ("reset_cuota", json!(3))] {
        let output = close(json!({"asignacion_id": 1, "estado": "terminado", key: value}));
        assert_eq!(output.status.code(), Some(2), "{key}");
        assert!(text(&output.stderr).contains(&format!("cierre.{key}")));
    }
    let output = close(json!({"asignacion_id": 1, "estado": "terminado",
                              "metricas": {"turnos": 3}, "aviso": "cuota"}));
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let metrics: String = rusqlite::Connection::open(orq.db())
        .unwrap()
        .query_row("SELECT metricas FROM asignaciones WHERE id=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&metrics).unwrap(),
        json!({"turnos": 3, "aviso": "cuota"})
    );
}

#[test]
fn forced_selection_rejects_blank_multiline_or_secret_motives_before_recording() {
    let orq = Orq::new();
    orq.apply(json!([["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let capacity = orq.capacity();
    let secret = format!("usa sk-{}", "a".repeat(20));
    for (motive, message) in [
        ("   ", "entre 1 y 200 caracteres"),
        ("ok\nAviso: falso", "una sola línea"),
        (secret.as_str(), "secreto"),
    ] {
        for record in [false, true] {
            let mut args = vec![
                "seleccionar",
                "--tarea",
                &task,
                "--capacidad",
                &capacity,
                "--ejecucion",
                "E1",
                "--forzar",
                "sim/b",
                "--motivo",
                motive,
            ];
            if record {
                args.push("--registrar");
            }
            let output = orq.run(&args);
            assert_eq!(output.status.code(), Some(2), "{motive:?}");
            assert!(
                text(&output.stderr).contains(message),
                "{}",
                text(&output.stderr)
            );
            assert!(!text(&output.stdout).contains("sk-"));
        }
    }
    let tasks: i64 = rusqlite::Connection::open(orq.db())
        .unwrap()
        .query_row("SELECT COUNT(*) FROM tareas", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tasks, 0);
}

#[test]
fn forced_selection_records_the_motive_and_the_automatic_alternative() {
    let orq = Orq::new();
    orq.apply(json!([["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let task = task("T1", "implementacion", "implementacion", "media");
    let normal = orq.select(task.clone(), &["--ejecucion", "E1"]);
    assert_eq!(chosen_model(&normal), "a");
    let forced = orq.select(
        task,
        &[
            "--ejecucion",
            "E1",
            "--registrar",
            "--forzar",
            "sim/b",
            "--motivo",
            "Disponibilidad del equipo",
        ],
    );
    assert_eq!(chosen_model(&forced), "b");
    assert_eq!(forced["accion"], "delegar");
    assert_eq!(forced["exploracion"], false);
    assert_eq!(forced["confianza"], "baja");
    assert_eq!(
        forced["motivo"],
        format!(
            "forzado por el orquestador: Disponibilidad del equipo; orq habría elegido sim/a ({})",
            normal["motivo"].as_str().unwrap()
        )
    );
    let history = History::open_read(&orq.db()).unwrap().unwrap();
    let rows = history.execution_selections("E1").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["id"], forced["seleccion_id"]);
    assert_eq!(rows[0]["modelo"], "b");
    assert_eq!(rows[0]["motivo"], forced["motivo"]);
}

#[test]
fn forced_selection_rejects_banned_models_and_requires_a_bounded_motive() {
    let orq = Orq::new();
    orq.json(&[
        "modelo",
        "banear",
        "--proveedor",
        "sim",
        "--modelo",
        "a",
        "--motivo",
        "baneado",
    ]);
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let oversized = "á".repeat(201);
    for (options, message) in [
        (
            &["--forzar", "sim/a", "--motivo", "prueba"][..],
            "baneado por el usuario",
        ),
        (&["--forzar", "sim/b"][..], "--motivo"),
        (&["--motivo", "prueba"][..], "--forzar"),
        (
            &["--forzar", "sim/b", "--motivo", &oversized][..],
            "entre 1 y 200 caracteres",
        ),
    ] {
        let mut args = vec!["seleccionar", "--tarea", &task];
        args.extend_from_slice(options);
        let output = orq.run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{options:?}: {}",
            text(&output.stderr)
        );
        assert!(
            text(&output.stderr).contains(message),
            "{options:?}: {}",
            text(&output.stderr)
        );
    }
}

#[test]
fn taxonomy_errors_match_with_without_and_during_registration() {
    let orq = Orq::new();
    for (category, subcategory, message, suggestion) in [
        (
            "frontend",
            None,
            "tarea.categorias: 'frontend' no están en la taxonomía",
            r#"; usa categorias: ["implementacion"] y subcategoria: "frontend""#,
        ),
        (
            "integracion",
            None,
            "tarea.categorias: 'integracion' no están en la taxonomía",
            r#"; usa categorias: ["testing"] y subcategoria: "integracion""#,
        ),
        (
            "exploracion",
            None,
            "tarea.categorias: 'exploracion' no están en la taxonomía",
            r#"; usa categorias: ["investigacion"]"#,
        ),
        (
            "revisor",
            None,
            "tarea.categorias: 'revisor' no están en la taxonomía",
            r#"; usa categorias: ["revision"]"#,
        ),
        (
            "implemntacion",
            None,
            "tarea.categorias: 'implemntacion' no están en la taxonomía",
            r#"; usa categorias: ["implementacion"]"#,
        ),
        (
            "implementacion",
            Some("visual"),
            "tarea.subcategoria: 'visual' no pertenece a 'implementacion'",
            "",
        ),
    ] {
        let mut task = task("T1", "implementacion", category, "media");
        if let Some(subcategory) = subcategory {
            task["subcategoria"] = subcategory.into();
        }
        let input = task.to_string();
        let base = ["seleccionar", "--tarea", &input];
        let query = orq.run(&base);
        let recorded = orq.run(&[
            base[0],
            base[1],
            base[2],
            "--ejecucion",
            "E1",
            "--registrar",
        ]);
        assert!(!orq.db().exists());
        task["ejecucion_id"] = "E1".into();
        let direct = orq.run(&["registrar", "tarea", "--datos", &task.to_string()]);
        for output in [&query, &recorded, &direct] {
            assert_eq!(output.status.code(), Some(2));
            assert!(text(&output.stderr).contains(message));
            assert!(text(&output.stderr).trim_end().ends_with(suggestion));
        }
        assert_eq!(query.stderr, recorded.stderr);
        assert_eq!(query.stderr, direct.stderr);
        fs::remove_file(orq.db()).unwrap();
    }
}

#[test]
fn disabled_automatic_quota_exits_two_and_manual_reading_remains_available() {
    let orq = Orq::new();
    let path = orq.dir.path().join("proveedores.json");
    let mut config: Value =
        serde_json::from_str(orq_engine::store::config::DEFAULT_PROVIDERS).unwrap();
    let codex = config["proveedores"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|provider| provider["id"] == "codex")
        .unwrap();
    codex["habilitado"] = false.into();
    fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    let rejected = orq.run_with_config(&path, &["cuota", "--proveedor", "codex"], None);
    assert_eq!(rejected.status.code(), Some(2));
    assert_eq!(
        text(&rejected.stderr),
        "error: codex está deshabilitado en proveedores.json: no se consulta su cuota\n"
    );
    let manual = orq.run_with_config(
        &path,
        &[
            "cuota",
            "--proveedor",
            "codex",
            "--presupuesto",
            "codex-suscripcion",
            "--restante",
            "9",
        ],
        None,
    );
    assert!(manual.status.success(), "{}", text(&manual.stderr));
}

#[test]
fn registrar_help_documents_the_evaluation_fields() {
    let output = Orq::new().run(&["registrar", "--help"]);
    assert!(output.status.success());
    let help = text(&output.stdout);
    for text in [
        "resultado: exito|parcial|fallo",
        "confianza (0–1)",
        "asignacion_id o tarea_id y proveedor",
    ] {
        assert!(help.contains(text));
    }
}

#[test]
fn json_stdout_pipe_preserves_raw_utf8() {
    let source = "mínimas y catálogo";
    let output = Orq::new().run(&[
        "cuota",
        "--presupuesto",
        "sim-plan",
        "--restante",
        "9",
        "--fuente",
        source,
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        output
            .stdout
            .windows(source.len())
            .any(|window| window == source.as_bytes())
    );
    assert!(!output.stdout.windows(4).any(|window| window == br"\u00"));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["lectura"]["fuente"], format!("manual: {source}"));
}

#[test]
fn forced_selection_lists_bypassed_limits_when_no_model_would_be_chosen() {
    let orq = Orq::new();
    let capacity = orq.dir.path().join("capacidad.json");
    let mut observation: Value = serde_json::from_str(&read_fixture("capacidad.json")).unwrap();
    observation["orquestador"] = Value::Null;
    observation["presupuestos"]["sim-plan"]["restante_pct"] = 8.into();
    observation["en_vuelo"]["sim"] = 2.into();
    fs::write(&capacity, serde_json::to_vec(&observation).unwrap()).unwrap();
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let result = orq.json(&[
        "seleccionar",
        "--tarea",
        &task,
        "--capacidad",
        capacity.to_str().unwrap(),
        "--forzar",
        "sim/b",
        "--motivo",
        "Ejecutar ahora",
    ]);
    assert_eq!(chosen_model(&result), "b");
    assert_eq!(
        result["motivo"],
        "forzado por el orquestador: Ejecutar ahora; orq no habría elegido ningún modelo"
    );
    let limitations = result["limitaciones"].as_array().unwrap();
    for phrase in ["reserva ignorada:", "concurrencia ignorada:"] {
        assert!(
            limitations
                .iter()
                .any(|note| note.as_str().unwrap().starts_with(phrase))
        );
    }
    assert!(
        limitations
            .iter()
            .all(|note| !note.as_str().unwrap().starts_with("evidencia ignorada:"))
    );
}

#[test]
fn cli_select_marks_launch_confirmation_family_and_validates_policy_field() {
    let orq = Orq::new();
    let config_path = orq.dir.path().join("proveedores.json");
    let policy_path = orq.dir.path().join("politica.json");
    let mut config: Value = serde_json::from_str(&read_fixture("proveedores.json")).unwrap();
    config["proveedores"][0]["modelos"][1]["familia"] = json!("gpt-astra");
    fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    fs::write(&policy_path, orq_engine::store::config::DEFAULT_POLICY).unwrap();

    let task = task("T1", "implementacion", "testing", "media").to_string();
    let capacity = orq.capacity();
    let run = |args: &[&str]| {
        support::clean_orq_command()
            .env("ORQ_DATA_DIR", orq.dir.path().join("datos"))
            .arg("--config")
            .arg(&config_path)
            .arg("--politica")
            .arg(&policy_path)
            .arg("--db")
            .arg(orq.db())
            .args(args)
            .output()
            .unwrap()
    };

    let output = run(&[
        "seleccionar",
        "--tarea",
        &task,
        "--capacidad",
        &capacity,
        "--forzar",
        "sim/b",
        "--motivo",
        "confirmación explícita",
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    let pending_pos = stdout.find("\"autorizacion_pendiente\"").unwrap();
    let confirm_pos = stdout
        .find("\"requiere_confirmacion_lanzamiento\": true")
        .unwrap();
    let reason_pos = stdout.find("\"motivo\"").unwrap();
    assert!(pending_pos < confirm_pos && confirm_pos < reason_pos);
    let selection: Value = serde_json::from_str(stdout).unwrap();
    assert_eq!(selection["requiere_confirmacion_lanzamiento"], true);
    assert!(
        selection["explicacion"]
            .as_str()
            .unwrap()
            .ends_with(
                "\nConfirmación: sim/b pertenece a la familia gpt-astra, que requiere confirmación del usuario en cada lanzamiento."
            )
    );

    let mut invalid_policy: Value =
        serde_json::from_str(orq_engine::store::config::DEFAULT_POLICY).unwrap();
    invalid_policy["familias_confirmacion_lanzamiento"] = json!([""]);
    fs::write(&policy_path, serde_json::to_vec(&invalid_policy).unwrap()).unwrap();
    let rejected = run(&["validar"]);
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        text(&rejected.stderr)
            .contains("familias_confirmacion_lanzamiento: lista de cadenas no vacías")
    );
}

#[test]
fn seleccionar_help_documents_forced_choice() {
    let output = Orq::new().run(&["seleccionar", "--help"]);
    assert_eq!(output.status.code(), Some(0));
    let help = text(&output.stdout);
    for flag in ["--forzar", "--motivo", "--excluir", "--asignar"] {
        assert!(help.contains(flag), "{flag}");
    }
}

#[test]
fn seleccionar_asignar_matches_manual_registration_and_uses_the_next_attempt() {
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let mut flows = Vec::new();
    for flag in ["--registrar", "--asignar"] {
        let orq = Orq::new();
        let config = astra_config(&orq);
        orq.json(&[
            "registrar",
            "ejecucion",
            "--datos",
            r#"{"id":"E1","orquestador_proveedor":"sim","orquestador_modelo":"a","modo":"noche",
                "autorizaciones":[{"familia":"gpt-astra","tareas":["T1"],"max_lanzamientos":2}]}"#,
        ]);
        orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "b"]);
        let mut selections = Vec::new();
        for attempt in 1..=2 {
            let mut selection = orq.json_with_config(
                &config,
                &[
                    "seleccionar",
                    "--tarea",
                    &task,
                    "--capacidad",
                    &orq.capacity(),
                    "--ejecucion",
                    "E1",
                    "--forzar",
                    "sim/b",
                    "--motivo",
                    "Astra autorizado",
                    flag,
                ],
            );
            assert_eq!(selection["autorizacion_id"], 1);
            assert!(selection.get("motivo_sin_asignar").is_none());
            let id = if flag == "--registrar" {
                assert!(selection.get("asignacion_id").is_none());
                let chosen = &selection["elegido"];
                let assignment = json!({
                    "ejecucion_id": "E1", "tarea_id": selection["tarea"], "intento": attempt,
                    "proveedor": chosen["proveedor"], "modelo": chosen["modelo"],
                    "adaptador": chosen["adaptador"], "esfuerzo": chosen["esfuerzo"],
                    "seleccion_id": selection["seleccion_id"], "exploracion": selection["exploracion"],
                });
                orq.json_with_config(
                    &config,
                    &[
                        "registrar",
                        "asignacion",
                        "--datos",
                        &assignment.to_string(),
                    ],
                )["asignacion_id"]
                    .clone()
            } else {
                selection
                    .as_object_mut()
                    .unwrap()
                    .remove("asignacion_id")
                    .unwrap()
            };
            assert_eq!(id, attempt);
            orq.json(&[
                "registrar",
                "cierre",
                "--datos",
                &json!({"asignacion_id": id, "estado": "terminado"}).to_string(),
            ]);
            selections.push(selection);
        }
        let history = History::open(&orq.db()).unwrap();
        let rows: Vec<_> = history
            .assignments_with_evaluations(Some("sim"), Some("b"))
            .unwrap()
            .into_iter()
            .map(|row| {
                let fields = [
                    "proveedor",
                    "modelo",
                    "adaptador",
                    "esfuerzo",
                    "seleccion_id",
                    "exploracion",
                    "familia",
                    "version_modelo",
                    "autorizacion_id",
                    "ejecucion_id",
                    "tarea_id",
                    "intento",
                ];
                fields.map(|field| row[field].clone())
            })
            .collect();
        assert_eq!(
            rows,
            [1, 2].map(|attempt| [
                json!("sim"),
                json!("b"),
                json!("simulado"),
                json!("alto"),
                json!(attempt),
                json!(0),
                json!("gpt-astra"),
                json!("1"),
                json!(1),
                json!("E1"),
                json!("T1"),
                json!(attempt)
            ])
        );
        flows.push((selections, rows));

        if flag == "--asignar" {
            let automatic = orq.run_with_config(
                &config,
                &[
                    "seleccionar",
                    "--tarea",
                    &task,
                    "--ejecucion",
                    "E1",
                    "--forzar",
                    "sim/b",
                    "--motivo",
                    "límite",
                    "--asignar",
                ],
                None,
            );
            let manual = orq.run_with_config(&config, &[
                "registrar", "asignacion", "--datos",
                r#"{"ejecucion_id":"E1","tarea_id":"T1","proveedor":"sim","modelo":"b","adaptador":"simulado"}"#,
            ], None);
            assert_eq!(automatic.status.code(), Some(2));
            assert_eq!(manual.status.code(), Some(2));
            assert!(automatic.stdout.is_empty());
            assert_eq!(automatic.stderr, manual.stderr);
            assert!(text(&automatic.stderr).contains("ya agotó sus 2 lanzamientos"));
            assert_eq!(
                orq.json(&["historial", "--json"]).as_array().unwrap().len(),
                2
            );
        }
    }
    assert_eq!(flows[0], flows[1]);
}

#[test]
fn seleccionar_asignar_reports_why_it_did_not_assign() {
    let orq = Orq::new();
    let config = astra_config(&orq);
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let no_execution = orq.run(&["seleccionar", "--tarea", &task, "--asignar"]);
    assert_eq!(no_execution.status.code(), Some(2));
    assert!(text(&no_execution.stderr).contains("--ejecucion"));
    orq.json(&[
        "registrar",
        "ejecucion",
        "--datos",
        r#"{"id":"E1","orquestador_proveedor":"sim","orquestador_modelo":"a"}"#,
    ]);
    orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "b"]);
    let cases: [(&[&str], &str); 3] = [
        (
            &["--forzar", "sim/b", "--motivo", "confirmación"],
            "confirmación por lanzamiento pendiente",
        ),
        (
            &["--forzar", "sim/c", "--motivo", "primera prueba"],
            "autorización de primera prueba pendiente",
        ),
        (
            &["--excluir", "sim/a,sim/b,sim/c"],
            "la acción no es delegar",
        ),
    ];
    for (extra, reason) in cases {
        let mut args = vec![
            "seleccionar",
            "--tarea",
            &task,
            "--ejecucion",
            "E1",
            "--asignar",
        ];
        args.extend_from_slice(extra);
        let selection = orq.json_with_config(&config, &args);
        assert_eq!(selection.get("asignacion_id"), Some(&Value::Null));
        assert_eq!(selection["motivo_sin_asignar"], reason);
        assert!(selection["seleccion_id"].is_i64());
    }
    assert_eq!(orq.json(&["historial", "--json"]), json!([]));
}

#[test]
fn seleccionar_asignar_respects_bans_and_night_mode() {
    let orq = Orq::new();
    let config = astra_config(&orq);
    orq.json(&[
        "registrar",
        "ejecucion",
        "--datos",
        r#"{"id":"E1","orquestador_proveedor":"sim","orquestador_modelo":"a","modo":"noche"}"#,
    ]);
    orq.json(&["modelo", "banear", "--proveedor", "sim", "--modelo", "a"]);
    orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "b"]);
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let selection = orq.json_with_config(
        &config,
        &[
            "seleccionar",
            "--tarea",
            &task,
            "--ejecucion",
            "E1",
            "--asignar",
        ],
    );
    assert_eq!(selection.get("asignacion_id"), Some(&Value::Null));
    for (reference, reason) in [
        ("sim/a", "baneado por el usuario"),
        (
            "sim/b",
            "la familia gpt-astra requiere confirmación del usuario",
        ),
        ("sim/c", "sim/c no está autorizado ni probado"),
    ] {
        let candidate = selection["candidatos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["ref"] == reference)
            .unwrap();
        assert!(candidate["excluido"].as_str().unwrap().contains(reason));
        let rejected = orq.run_with_config(
            &config,
            &[
                "seleccionar",
                "--tarea",
                &task,
                "--ejecucion",
                "E1",
                "--forzar",
                reference,
                "--motivo",
                "prueba",
                "--asignar",
            ],
            None,
        );
        assert_eq!(rejected.status.code(), Some(2));
        assert!(text(&rejected.stderr).contains(reason));
        assert!(rejected.stdout.is_empty());
    }
    assert_eq!(orq.json(&["historial", "--json"]), json!([]));
}

#[test]
fn seleccionar_asignar_rechecks_coverage_when_a_normal_selection_relies_on_it() {
    let orq = Orq::new();
    let config = astra_config(&orq);
    orq.json(&[
        "registrar",
        "ejecucion",
        "--datos",
        r#"{"id":"E1","orquestador_proveedor":"sim","orquestador_modelo":"a",
            "autorizaciones":[{"familia":"gpt-astra","max_lanzamientos":1}]}"#,
    ]);
    orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "b"]);
    let task = task("T1", "implementacion", "implementacion", "media").to_string();
    let selection = orq.json_with_config(
        &config,
        &[
            "seleccionar",
            "--tarea",
            &task,
            "--ejecucion",
            "E1",
            "--registrar",
            "--forzar",
            "sim/b",
            "--motivo",
            "Astra autorizado",
        ],
    );
    assert_eq!(selection["autorizacion_id"], 1);
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(orq.dir.path().join("datos").into_os_string()),
        local_data: None,
    })
    .unwrap();
    let context = CommandContext::load(
        &root,
        Overrides {
            config: Some(&config),
            policy: Some(&fixture("politica.json")),
            db: Some(&orq.db()),
        },
        &REGISTRY,
    )
    .unwrap();
    let mut history = context.write_history().unwrap();
    let data: Row = serde_json::from_value(json!({
        "ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim", "modelo": "b",
        "adaptador": "simulado", "seleccion_id": selection["seleccion_id"],
    }))
    .unwrap();
    let recorded = record_assignment(&context, &mut history, data.clone(), false).unwrap();
    assert!(
        history
            .assignment_authorization(recorded)
            .unwrap()
            .is_some()
    );
    let error = record_assignment(&context, &mut history, data.clone(), true).unwrap_err();
    assert_eq!(
        error.to_string(),
        "la autorización 1 de gpt-astra ya agotó sus 1 lanzamientos"
    );
    assert_eq!(history.attempts("E1", &json!("T1")).unwrap().len(), 1);
    let manual = record_assignment(&context, &mut history, data, false).unwrap();
    assert!(history.assignment_authorization(manual).unwrap().is_none());
}

fn astra_config(orq: &Orq) -> PathBuf {
    let path = orq.dir.path().join("proveedores.json");
    let mut config: Value = serde_json::from_str(&read_fixture("proveedores.json")).unwrap();
    config["proveedores"][0]["modelos"][1]["familia"] = json!("gpt-astra");
    fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    path
}

fn low_risk_task(id: Value) -> Value {
    json!({"id": id, "rol": "implementacion", "complejidad": 1, "criticidad": "baja",
           "categorias": ["documentacion"], "verificable": true, "reversible": true})
}

#[test]
fn exploration_follows_recorded_selections_of_the_execution() {
    let orq = Orq::new();
    let mut config: Value = serde_json::from_str(&read_fixture("proveedores.json")).unwrap();
    config["proveedores"][0]["modelos"][2]["gama"] = json!("ligero");
    let config_path = orq.dir.path().join("proveedores.json");
    fs::write(&config_path, config.to_string()).unwrap();
    orq.apply(json!([["ejecucion", {"id": "E", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}]]));
    let capacity = orq.capacity();
    let select = |task: Value, extra: &[&str]| {
        let task = task.to_string();
        let mut args = vec!["seleccionar", "--tarea", &task, "--capacidad", &capacity];
        args.extend(extra);
        let output = orq.run_with_config(&config_path, &args, None);
        assert!(output.status.success(), "{}", text(&output.stderr));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let selections: Vec<Value> = (0..5)
        .map(|index| {
            select(
                low_risk_task(json!(format!("T{index}"))),
                &["--ejecucion", "E", "--registrar"],
            )
        })
        .collect();
    let explorations: Vec<&Value> = selections
        .iter()
        .map(|selection| &selection["exploracion"])
        .collect();
    assert_eq!(explorations, [false, false, false, false, true]);
    assert_eq!(chosen_model(&selections[4]), "c");
    assert_eq!(
        select(low_risk_task(json!("T5")), &[])["exploracion"],
        false
    );
}

#[test]
fn task_numeric_id_and_decimal_complexity_follow_the_contract() {
    let orq = Orq::new();
    let numeric = orq.select(low_risk_task(json!(13)), &[]);
    assert_eq!(numeric["tarea"], 13);
    assert_eq!(numeric["autorizacion_pendiente"]["tarea_id"], 13);
    let mut decimal = low_risk_task(json!("T"));
    decimal["complejidad"] = json!(2.5);
    let selection = orq.select(decimal, &[]);
    assert!(
        selection["explicacion"]
            .as_str()
            .unwrap()
            .starts_with("Tarea: T (documentacion, complejidad 2.5, criticidad baja).\n"),
        "{}",
        selection["explicacion"]
    );
}

#[test]
fn read_queries_leave_no_sqlite_sidecars() {
    let orq = Orq::seeded();
    for args in [
        &["historial", "--json"][..],
        &["stats", "--json"],
        &["modelo", "listar", "--json"],
    ] {
        orq.json(args);
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = orq.db().into_os_string();
            sidecar.push(suffix);
            assert!(!Path::new(&sidecar).exists(), "{args:?}{suffix}");
        }
    }
}

#[test]
fn invalid_quota_metrics_cannot_poison_history() {
    let orq = Orq::seeded();
    let mut recorded = task("T1", "implementacion", "implementacion", "media");
    recorded["ejecucion_id"] = "E1".into();
    let ids = orq.apply(json!([
        ["tarea", recorded],
        ["asignacion", {"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim", "modelo": "a",
                        "version_modelo": "1", "adaptador": "simulado"}]
    ]));
    let close_quota = |quota: Value| {
        let data =
            json!({"asignacion_id": ids[0], "estado": "terminado", "metricas": {"cuota": quota}});
        orq.run(&["registrar", "cierre", "--datos", &data.to_string()])
    };
    let close = |observed: Value| {
        close_quota(json!([{"presupuesto": "sim-plan", "delta_pct": 2, "observado": observed}]))
    };
    let stored = || -> (String, Option<String>) {
        rusqlite::Connection::open(orq.db())
            .unwrap()
            .query_row(
                "SELECT estado, metricas FROM asignaciones WHERE id=?",
                [ids[0]],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    for (invalid, type_name) in [
        (json!(1), "número"),
        (json!("false"), "cadena"),
        (json!({}), "objeto"),
    ] {
        let output = close(invalid);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            text(&output.stderr),
            format!(
                "error: cierre.metricas.cuota[].observado: tipo no válido ({type_name}), se esperaba un booleano\n"
            )
        );
        assert_eq!(stored(), ("lanzado".into(), None));
    }
    for (invalid, type_name) in [
        (
            json!({"presupuesto": "sim-plan", "observado": true}),
            "objeto",
        ),
        (json!("sim-plan"), "cadena"),
        (json!(1), "número"),
        (json!(true), "booleano"),
    ] {
        let output = close_quota(invalid);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            text(&output.stderr),
            format!(
                "error: cierre.metricas.cuota: tipo no válido ({type_name}), se esperaba una lista\n"
            )
        );
        assert_eq!(stored(), ("lanzado".into(), None));
    }
    let selection = task("T2", "implementacion", "implementacion", "media");
    for observed in [json!(true), json!(false), json!(null)] {
        let output = close(observed);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(stored().0, "terminado");
        assert!(
            !orq.json(&["stats", "--json"])
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(orq.select(selection.clone(), &[])["elegido"].is_object());
    }
}

#[test]
fn invalid_boolean_diagnostics_do_not_echo_secret_values() {
    let orq = Orq::new();
    let secret = "sk-ABCDEFGHIJKLMNOPQRST";
    let capacity = orq.capacity();
    for flag in [
        "verificable",
        "reversible",
        "requiere_build",
        "requiere_red",
        "requiere_escritura_comandos",
        "sin_sandbox_autorizado",
    ] {
        let mut task = task("T1", "implementacion", "implementacion", "media");
        task[flag] = secret.into();
        let task = task.to_string();
        let output = orq.run(&["seleccionar", "--tarea", &task, "--capacidad", &capacity]);
        assert_eq!(output.status.code(), Some(1), "{flag}");
        assert_eq!(
            text(&output.stderr),
            format!(
                "error: tarea no válida: {flag}: tipo no válido (cadena), se esperaba un booleano\n"
            )
        );
        assert!(!text(&output.stdout).contains(secret));
    }

    let mut blocked: Value = serde_json::from_str(&read_fixture("capacidad.json")).unwrap();
    blocked["presupuestos"]["sim-plan"]["bloqueado"] = secret.into();
    let blocked_path = orq.dir.path().join("capacidad-bloqueada.json");
    fs::write(&blocked_path, blocked.to_string()).unwrap();
    let blocked_path = blocked_path.display().to_string();
    let valid = task("T1", "implementacion", "implementacion", "media").to_string();
    let output = orq.run(&[
        "seleccionar",
        "--tarea",
        &valid,
        "--capacidad",
        &blocked_path,
    ]);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(&format!(
            "error: capacidad no válida en {blocked_path}: bloqueado: tipo no válido (cadena), se esperaba un booleano"
        )),
        "{stderr}"
    );
    assert!(!stderr.contains(secret));

    let plan = json!({"tareas": [{"id": "P1", "solo_lectura": secret}]}).to_string();
    let output = orq.run(&["validar-plan", &plan]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        "error: plan: solo_lectura: tipo no válido (cadena), se esperaba un booleano\n"
    );
    assert!(!text(&output.stdout).contains(secret));
    assert!(!orq.db().exists());
}

#[test]
fn unescaped_stored_categories_reach_stats_and_count_operational_failures() {
    let orq = Orq::new();
    let mut task = task("T", "implementacion", "implementacion", "media");
    task["ejecucion_id"] = "E1".into();
    let assignment = json!({"ejecucion_id": "E1", "tarea_id": "T", "proveedor": "sim", "modelo": "a",
                            "adaptador": "otro"});
    let ids = orq.apply(json!([
        ["ejecucion", {"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}],
        ["tarea", task],
        ["asignacion", assignment],
        ["cierre", {"asignacion_id": 1, "estado": "fallido", "causa_fallo": "infraestructura"}],
        ["asignacion", assignment],
        ["cierre", {"asignacion_id": 2, "estado": "terminado"}],
        ["evaluacion", {"asignacion_id": 2, "fuente": "usuario", "confianza": 1, "resultado": "exito",
                        "fecha": "2099-01-01T00:00:00+00:00"}]
    ]));
    assert_eq!(ids, [1, 2]);
    let set_state = |sql: &str| {
        rusqlite::Connection::open(orq.db())
            .unwrap()
            .execute_batch(sql)
            .unwrap();
    };
    set_state(
        "UPDATE tareas SET categorias='[\"diseño\"]'; UPDATE asignaciones SET estado='lanzado' WHERE id=1;",
    );
    let scored = orq.json(&["stats", "--json"]);
    let [row] = scored.as_array().unwrap().as_slice() else {
        panic!("{scored}");
    };
    assert_eq!(
        (&row["modelo"], &row["categoria"], &row["fallos_operativos"]),
        (&json!("a"), &json!("diseño"), &json!(0))
    );
    set_state("UPDATE asignaciones SET estado='fallido' WHERE id=1;");
    let mut expected = row.clone();
    expected["fallos_operativos"] = 1.into();
    assert_eq!(orq.json(&["stats", "--json"]), json!([expected]));
}
