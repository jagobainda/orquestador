mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::{Local, TimeDelta};
use orq_engine::store::history::History;
use serde_json::{Map, Value, json};
use support::text;
use tempfile::TempDir;

const CONFIRMATION: &str =
    "la familia gpt-astra requiere confirmación del usuario en cada lanzamiento";
const UNTESTED: &str = "sim/c no está autorizado ni probado";

struct Orq {
    dir: TempDir,
    policy: PathBuf,
}

impl Orq {
    fn new() -> Self {
        Self::with_family("gpt-astra")
    }

    fn with_family(family: &str) -> Self {
        let orq = Self {
            dir: tempfile::tempdir().unwrap(),
            policy: fixture("politica.json"),
        };
        fs::write(orq.config(), providers_with_family(family).to_string()).unwrap();
        orq
    }

    fn install_data(&self) {
        let data = self.path("datos");
        fs::create_dir_all(&data).unwrap();
        fs::write(
            data.join("proveedores.json"),
            providers_with_family("gpt-astra").to_string(),
        )
        .unwrap();
        fs::copy(fixture("politica.json"), data.join("politica.json")).unwrap();
    }

    fn edit_models(&self, edit: impl FnOnce(&mut Value)) {
        let mut providers: Value =
            serde_json::from_str(&fs::read_to_string(self.config()).unwrap()).unwrap();
        edit(&mut providers["proveedores"][0]["modelos"]);
        fs::write(self.config(), providers.to_string()).unwrap();
    }

    fn authorize(&self, model: &str) {
        self.json(&[
            "modelo",
            "autorizar",
            "--proveedor",
            "sim",
            "--modelo",
            model,
        ]);
    }

    fn stored_models(&self) -> Value {
        let connection = rusqlite::Connection::open(self.db()).unwrap();
        let mut statement = connection
            .prepare("SELECT modelo, version_modelo, familia FROM asignaciones ORDER BY id")
            .unwrap();
        let rows = statement
            .query_map([], |row| {
                Ok(json!([
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?
                ]))
            })
            .unwrap();
        Value::Array(rows.map(Result::unwrap).collect())
    }

    fn relax_policy(&mut self) {
        let mut policy: Value =
            serde_json::from_str(&fs::read_to_string(&self.policy).unwrap()).unwrap();
        policy["familias_confirmacion_lanzamiento"] = json!([]);
        self.policy = self.path("politica-relajada.json");
        fs::write(&self.policy, policy.to_string()).unwrap();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn config(&self) -> PathBuf {
        self.path("proveedores.json")
    }

    fn db(&self) -> PathBuf {
        self.path("h.sqlite3")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = support::clean_orq_command();
        command
            .env("PATH", self.dir.path())
            .env("ORQ_DATA_DIR", self.path("datos"))
            .env("ORQUESTADOR_SIMULADO", "1")
            .env("ORQ_SIMULATED_BIN", fake_worker())
            .arg("--config")
            .arg(self.config())
            .arg("--politica")
            .arg(&self.policy)
            .arg("--db")
            .arg(self.db())
            .args(args)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn stdout(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        text(&output.stdout).to_owned()
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.stdout(args)).unwrap()
    }

    fn rejected(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "", "{args:?}");
        text(&output.stderr).to_owned()
    }

    fn record(&self, kind: &str, data: Value) -> Value {
        self.json(&["registrar", kind, "--datos", &data.to_string()])
    }

    fn record_rejected(&self, kind: &str, data: Value) -> String {
        self.rejected(&["registrar", kind, "--datos", &data.to_string()])
    }

    fn execution(&self, id: &str, mode: Option<&str>) {
        let mut data = json!({"id": id, "orquestador_proveedor": "sim", "orquestador_modelo": "a"});
        if let Some(mode) = mode {
            data["modo"] = mode.into();
        }
        self.record("ejecucion", data);
        self.record(
            "tarea",
            json!({"ejecucion_id": id, "id": "T1", "rol": "implementacion",
                   "categorias": ["testing"], "complejidad": 2, "criticidad": "media"}),
        );
    }

    fn night(&self) {
        self.execution("E1", Some("noche"));
        self.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "a"]);
    }

    fn assignment(&self, execution: &str, model: &str) -> Value {
        self.record("asignacion", assignment_data(execution, model))["asignacion_id"].clone()
    }

    fn unchecked_assignment(&self, execution: &str, model: &str) -> String {
        History::open(&self.db())
            .unwrap()
            .record_assignment(&row(assignment_data(execution, model)))
            .unwrap()
            .to_string()
    }

    fn task(&self, execution: &str, task: &str) {
        self.record(
            "tarea",
            json!({"ejecucion_id": execution, "id": task, "rol": "implementacion",
                   "categorias": ["testing"], "complejidad": 2, "criticidad": "media"}),
        );
    }

    fn authorized_execution(&self, id: &str, mode: &str, authorizations: Value) {
        self.record(
            "ejecucion",
            json!({"id": id, "orquestador_proveedor": "sim", "orquestador_modelo": "a",
                   "modo": mode, "autorizaciones": authorizations}),
        );
        self.task(id, "T1");
        self.task(id, "T2");
        for model in ["a", "b"] {
            self.json(&[
                "modelo",
                "autorizar",
                "--proveedor",
                "sim",
                "--modelo",
                model,
            ]);
        }
    }

    fn task_assignment(&self, execution: &str, task: &str, model: &str) -> Output {
        let mut data = assignment_data(execution, model);
        data["tarea_id"] = task.into();
        self.run(&["registrar", "asignacion", "--datos", &data.to_string()])
    }

    fn stored_authorization(&self, assignment: &Value) -> Value {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(
                "SELECT autorizacion_id FROM asignaciones WHERE id=?",
                [assignment.as_i64().unwrap()],
                |row| Ok(json!(row.get::<_, Option<i64>>(0)?)),
            )
            .unwrap()
    }

    fn select(&self, execution: &str, extra: &[&str]) -> Output {
        self.select_task(execution, "T1", extra)
    }

    fn select_task(&self, execution: &str, task: &str, extra: &[&str]) -> Output {
        let task = json!({"id": task, "rol": "implementacion", "categorias": ["testing"],
                          "complejidad": 2, "criticidad": "media"})
        .to_string();
        let capacity = fixture("capacidad.json").display().to_string();
        let mut args = vec![
            "seleccionar",
            "--tarea",
            &task,
            "--capacidad",
            &capacity,
            "--ejecucion",
            execution,
        ];
        args.extend(extra);
        self.run(&args)
    }

    fn selected(&self, execution: &str, extra: &[&str]) -> (String, Value) {
        let output = self.select(execution, extra);
        assert!(output.status.success(), "{}", text(&output.stderr));
        let stdout = text(&output.stdout).to_owned();
        let value = serde_json::from_str(&stdout).unwrap();
        (stdout, value)
    }

    fn launch_args(&self, verb: &str, model: &str, assignment: Option<&str>) -> Vec<String> {
        let mut args: Vec<String> = [
            verb,
            "--proveedor",
            "sim",
            "--modelo",
            model,
            "--rol",
            "implementacion",
            "--repo",
        ]
        .map(str::to_owned)
        .to_vec();
        args.push(self.dir.path().display().to_string());
        let mut paths = vec![("--salida", self.path("informes").join("informe.md"))];
        if verb == "lanzar" {
            let brief = self.path("brief.md");
            fs::write(&brief, "SALIDA=0").unwrap();
            paths.push(("--brief", brief));
            paths.push(("--meta", self.path("lanzamiento").join("meta.json")));
        }
        for (flag, path) in paths {
            args.push(flag.to_owned());
            args.push(path.display().to_string());
        }
        if let Some(assignment) = assignment {
            args.push("--asignacion".to_owned());
            args.push(assignment.to_owned());
        }
        args
    }

    fn launch_run(&self, verb: &str, model: &str, assignment: Option<&str>) -> Output {
        let args = self.launch_args(verb, model, assignment);
        self.run(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn count(&self, table: &str) -> i64 {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn assignment_row(&self, id: &str) -> Value {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(
                "SELECT estado, causa_fallo, duracion_s, codigo_salida FROM asignaciones WHERE id=?",
                [id.parse::<i64>().unwrap()],
                |row| {
                    Ok(json!([
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<f64>>(2)?,
                        row.get::<_, Option<i64>>(3)?
                    ]))
                },
            )
            .unwrap()
    }

    fn launch_state(&self, id: &str) -> Value {
        rusqlite::Connection::open(self.db())
            .unwrap()
            .query_row(
                "SELECT estado, pid, fin FROM asignaciones WHERE id=?",
                [id.parse::<i64>().unwrap()],
                |row| {
                    Ok(json!([
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<String>>(2)?
                    ]))
                },
            )
            .unwrap()
    }
}

fn fixture(name: &str) -> PathBuf {
    support::fixture("selection", name)
}

fn providers_with_family(family: &str) -> Value {
    let mut providers: Value =
        serde_json::from_str(&fs::read_to_string(fixture("proveedores.json")).unwrap()).unwrap();
    providers["proveedores"][0]["modelos"][1]["familia"] = json!(family);
    providers
}

fn fake_worker() -> &'static Path {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../e2e/fake-cli/src/main.rs")
            .canonicalize()
            .unwrap();
        support::compile_fake("orq-night-mode", "fake-worker", &source)
    })
}

fn assignment_data(execution: &str, model: &str) -> Value {
    json!({"ejecucion_id": execution, "tarea_id": "T1", "proveedor": "sim", "modelo": model,
           "adaptador": "simulado"})
}

fn row(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn night_error(reason: &str) -> String {
    format!("error: la ejecución E1 está en modo noche: {reason}\n")
}

fn excluded<'a>(selection: &'a Value, reference: &str) -> &'a Value {
    &selection["candidatos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["ref"] == reference)
        .unwrap()["excluido"]
}

#[test]
fn execution_mode_accepts_normal_or_night_and_never_changes() {
    let orq = Orq::new();
    for mode in [json!("dia"), json!(1), json!(true)] {
        assert_eq!(
            orq.record_rejected(
                "ejecucion",
                json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a", "modo": mode}),
            ),
            "error: ejecucion.modo: uno de 'normal', 'noche'\n"
        );
    }
    let night = json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a", "modo": "noche"});
    assert_eq!(
        orq.record("ejecucion", night.clone()),
        json!({"ejecucion_id": "E1"})
    );
    let mut normal = night.clone();
    normal["modo"] = json!("normal");
    assert_eq!(
        orq.record_rejected("ejecucion", normal),
        "error: la ejecución E1 ya existe con modo noche\n"
    );
    let mut unspecified = night;
    unspecified["modo"] = Value::Null;
    assert_eq!(
        orq.record("ejecucion", unspecified),
        json!({"ejecucion_id": "E1"})
    );
    let help = orq.stdout(&["registrar", "--help"]);
    assert!(
        help.contains("modo: normal|noche (por defecto normal)"),
        "{help}"
    );
}

#[test]
fn night_selection_excludes_confirmation_families_and_untested_models() {
    let orq = Orq::new();
    orq.night();
    let (stdout, selection) = orq.selected("E1", &[]);
    assert!(
        stdout.contains("\"tarea\": \"T1\",\n  \"modo\": \"noche\",\n  \"accion\": "),
        "{stdout}"
    );
    assert_eq!(selection["elegido"]["modelo"], "a");
    assert_eq!(selection["requiere_autorizacion_usuario"], false);
    assert_eq!(selection["autorizacion_pendiente"], Value::Null);
    assert!(selection.get("requiere_confirmacion_lanzamiento").is_none());
    assert_eq!(
        excluded(&selection, "sim/b"),
        &json!(format!("modo noche: {CONFIRMATION}"))
    );
    assert_eq!(
        excluded(&selection, "sim/c"),
        &json!(format!("modo noche: {UNTESTED}"))
    );

    let (_, kept) = orq.selected("E1", &["--excluir", "sim/b"]);
    assert_eq!(
        excluded(&kept, "sim/b"),
        "descartado por el usuario para esta tarea"
    );

    let (_, none) = orq.selected("E1", &["--excluir", "sim/a"]);
    assert_eq!(none["elegido"], Value::Null);
    assert_eq!(none["requiere_autorizacion_usuario"], false);
    assert!(none.get("requiere_confirmacion_lanzamiento").is_none());
    assert_eq!(none["modo"], "noche");
}

#[test]
fn night_selection_rejects_forcing_an_excluded_model_without_recording() {
    let orq = Orq::new();
    orq.night();
    for (model, reason) in [("sim/b", CONFIRMATION), ("sim/c", UNTESTED)] {
        let output = orq.select(
            "E1",
            &["--forzar", model, "--motivo", "prueba", "--registrar"],
        );
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(text(&output.stdout), "");
        assert_eq!(text(&output.stderr), night_error(reason));
    }
    assert_eq!(orq.count("selecciones"), 0);
    let (_, forced) = orq.selected("E1", &["--forzar", "sim/a", "--motivo", "prueba"]);
    assert_eq!(forced["elegido"]["modelo"], "a");
    assert_eq!(forced["modo"], "noche");
}

#[test]
fn normal_and_unknown_executions_select_as_before() {
    let orq = Orq::new();
    orq.execution("E2", None);
    for execution in ["E2", "E9"] {
        let (stdout, selection) = orq.selected(execution, &[]);
        assert!(selection.get("modo").is_none(), "{stdout}");
        assert!(!stdout.contains("modo noche"), "{stdout}");
    }
    let (_, forced) = orq.selected("E2", &["--forzar", "sim/b", "--motivo", "prueba"]);
    assert_eq!(forced["requiere_confirmacion_lanzamiento"], true);
    assert_eq!(forced["requiere_autorizacion_usuario"], true);
}

#[test]
fn night_assignments_reject_excluded_models_without_writing() {
    let orq = Orq::new();
    orq.night();
    orq.execution("E2", None);
    for (data, message) in [
        (assignment_data("E1", "b"), night_error(CONFIRMATION)),
        (
            json!({"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim", "modelo": "b",
                   "familia": "otra", "adaptador": "simulado"}),
            "error: asignacion.familia: otra no coincide con la configuración de sim/b (gpt-astra)\n"
                .to_owned(),
        ),
        (assignment_data("E1", "c"), night_error(UNTESTED)),
    ] {
        assert_eq!(orq.record_rejected("asignacion", data), message);
    }
    assert_eq!(orq.count("asignaciones"), 0);
    assert_eq!(orq.assignment("E1", "a"), json!(1));
    assert_eq!(orq.assignment("E2", "c"), json!(2));
    assert_eq!(orq.assignment("E1", "c"), json!(3));
}

#[test]
fn night_assignments_check_the_configured_version_not_the_recorded_one() {
    let orq = Orq::new();
    orq.night();
    orq.execution("E2", None);
    let mut tested = assignment_data("E2", "c");
    tested["version_modelo"] = json!("1");
    assert_eq!(
        orq.record("asignacion", tested.clone()),
        json!({"asignacion_id": 1})
    );
    tested["ejecucion_id"] = json!("E1");
    assert_eq!(
        orq.record_rejected("asignacion", tested),
        "error: asignacion.version_modelo: 1 no coincide con la configuración de sim/c (2)\n"
    );
    assert_eq!(orq.count("asignaciones"), 1);
}

#[test]
fn night_command_checks_the_model_to_launch_without_its_own_assignment() {
    let orq = Orq::new();
    orq.night();
    let authorized = orq.assignment("E1", "a").to_string();
    let untested = orq.unchecked_assignment("E1", "c");
    let rejected = |model: &str, assignment: &str| {
        let output = orq.launch_run("comando", model, Some(assignment));
        assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
        text(&output.stderr).to_owned()
    };
    assert_eq!(rejected("b", &authorized), night_error(CONFIRMATION));
    assert_eq!(rejected("c", &untested), night_error(UNTESTED));
    assert_eq!(rejected("a", "999"), "error: asignación 999 inexistente\n");
    for (model, assignment) in [("a", Some(authorized.as_str())), ("b", None), ("c", None)] {
        let output = orq.launch_run("comando", model, assignment);
        assert!(output.status.success(), "{}", text(&output.stderr));
    }
    let help = orq.stdout(&["comando", "--help"]);
    assert!(help.contains("--asignacion"), "{help}");
}

#[test]
fn night_launch_rejection_closes_the_assignment_and_creates_nothing() {
    let orq = Orq::new();
    orq.night();
    let confirmation = orq.unchecked_assignment("E1", "b");
    let output = orq.launch_run("lanzar", "b", Some(&confirmation));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(text(&output.stderr), night_error(CONFIRMATION));
    assert_eq!(
        orq.assignment_row(&confirmation),
        json!(["fallido", "infraestructura", 0.0, null])
    );
    assert!(!orq.path("lanzamiento").exists());
    assert!(!orq.path("informes").exists());

    let authorized = orq.assignment("E1", "a").to_string();
    let output = orq.launch_run("lanzar", "a", Some(&authorized));
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(orq.assignment_row(&authorized)[0], "terminado");
}

#[test]
fn normal_launch_with_an_assignment_ignores_the_night_rules() {
    let orq = Orq::new();
    orq.execution("E2", None);
    let untested = orq.unchecked_assignment("E2", "c");
    let output = orq.launch_run("comando", "b", Some(&untested));
    assert!(output.status.success(), "{}", text(&output.stderr));
    let output = orq.launch_run("lanzar", "c", Some(&untested));
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn a_tampered_mode_in_the_history_is_rejected() {
    let orq = Orq::new();
    orq.night();
    let assignment = orq.unchecked_assignment("E1", "a");
    let raw = rusqlite::Connection::open(orq.db()).unwrap();
    raw.pragma_update(None, "ignore_check_constraints", "ON")
        .unwrap();
    raw.execute("UPDATE ejecuciones SET modo='dia' WHERE id='E1'", [])
        .unwrap();
    drop(raw);
    let expected = "error: la ejecución E1 tiene un modo no válido en el histórico: dia\n";
    let output = orq.select("E1", &[]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stderr), expected);
    let output = orq.launch_run("comando", "a", Some(&assignment));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stderr), expected);
}

fn assert_night_barrier_holds_for_b(orq: &Orq) {
    orq.night();
    orq.json(&["modelo", "autorizar", "--proveedor", "sim", "--modelo", "b"]);
    let (_, selection) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&selection, "sim/b"),
        &json!(format!("modo noche: {CONFIRMATION}"))
    );
    let forced = orq.select("E1", &["--forzar", "sim/b", "--motivo", "prueba"]);
    assert_eq!(forced.status.code(), Some(2));
    assert_eq!(text(&forced.stderr), night_error(CONFIRMATION));
    assert_eq!(
        orq.record_rejected("asignacion", assignment_data("E1", "b")),
        night_error(CONFIRMATION)
    );
    let unchecked = orq.unchecked_assignment("E1", "b");
    for verb in ["comando", "lanzar"] {
        let output = orq.launch_run(verb, "b", Some(&unchecked));
        assert_eq!(output.status.code(), Some(2), "{verb}");
        assert_eq!(text(&output.stderr), night_error(CONFIRMATION), "{verb}");
    }
}

#[test]
fn a_relaxed_policy_does_not_lift_the_night_barrier() {
    for installed in [false, true] {
        let mut orq = Orq::new();
        if installed {
            orq.install_data();
        }
        orq.relax_policy();
        assert_night_barrier_holds_for_b(&orq);
        orq.execution("E2", None);
        let (_, normal) = orq.selected("E2", &["--forzar", "sim/b", "--motivo", "prueba"]);
        assert!(normal.get("requiere_confirmacion_lanzamiento").is_none());
    }
}

#[test]
fn another_configuration_does_not_change_the_installed_model_family_at_night() {
    let orq = Orq::with_family("otra");
    orq.install_data();
    assert_night_barrier_holds_for_b(&orq);
}

#[test]
fn installed_files_are_read_separately_at_night() {
    let orq = Orq::with_family("otra");
    orq.install_data();
    fs::remove_file(orq.path("datos").join("politica.json")).unwrap();
    assert_night_barrier_holds_for_b(&orq);
}

#[test]
fn an_unreadable_installed_file_closes_the_night_barrier() {
    for broken in ["politica.json", "proveedores.json"] {
        let mut orq = Orq::with_family("otra");
        orq.install_data();
        orq.relax_policy();
        orq.night();
        let path = orq.path("datos").join(broken);
        fs::write(&path, "{").unwrap();
        let prefix = format!(
            "error: no se puede usar {} de la raíz de datos: ",
            path.display()
        );
        let unchecked = orq.unchecked_assignment("E1", "b");
        let outputs = [
            orq.select("E1", &[]),
            orq.task_assignment("E1", "T1", "b"),
            orq.launch_run("comando", "b", Some(&unchecked)),
            orq.launch_run("lanzar", "b", Some(&unchecked)),
        ];
        for output in outputs {
            assert_eq!(output.status.code(), Some(2), "{broken}");
            assert_eq!(text(&output.stdout), "", "{broken}");
            assert!(
                text(&output.stderr).starts_with(&prefix),
                "{broken}: {}",
                text(&output.stderr)
            );
        }
        assert_eq!(orq.count("asignaciones"), 1, "{broken}");
        orq.execution("E2", None);
        let (_, normal) = orq.selected("E2", &[]);
        assert!(normal.get("modo").is_none(), "{broken}");
    }
}

fn assigned(output: &Output) -> Value {
    assert!(output.status.success(), "{}", text(&output.stderr));
    serde_json::from_str::<Value>(text(&output.stdout)).unwrap()["asignacion_id"].clone()
}

#[test]
fn registered_authorizations_are_validated_before_writing() {
    let orq = Orq::new();
    let execution = |authorizations: Value| {
        json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a",
               "autorizaciones": authorizations})
    };
    let prefix = "error: ejecucion.autorizaciones";
    for (authorizations, message) in [
        (
            json!({"familia": "gpt-astra"}),
            format!("{prefix}: tipo no válido (objeto), se esperaba una lista\n"),
        ),
        (
            json!(["gpt-astra"]),
            format!("{prefix}[0]: tipo no válido (cadena), se esperaba un objeto\n"),
        ),
        (
            json!([{"familia": "a"}]),
            format!("{prefix}[0].familia: a no requiere confirmación por lanzamiento\n"),
        ),
        (
            json!([{"tareas": ["T1"]}]),
            format!("{prefix}[0].familia es obligatoria\n"),
        ),
        (
            json!([{"familia": "gpt-astra", "proveedor": "sim"}]),
            format!("{prefix}[0].proveedor: clave desconocida\n"),
        ),
        (
            json!([{"familia": "claude-fable"}, {"familia": "gpt-astra", "tareas": []}]),
            format!(
                "{prefix}[1].tareas: debe ser una lista no vacía de IDs de tarea sin repetir\n"
            ),
        ),
        (
            json!([{"familia": "gpt-astra", "tareas": ["T1", "T1"]}]),
            format!(
                "{prefix}[0].tareas: debe ser una lista no vacía de IDs de tarea sin repetir\n"
            ),
        ),
        (
            json!([{"familia": "gpt-astra", "max_lanzamientos": 0}]),
            format!("{prefix}[0].max_lanzamientos: debe ser un entero mayor o igual que 1\n"),
        ),
        (
            json!([{"familia": "gpt-astra"}, {"familia": "gpt-astra", "tareas": ["T1"]}]),
            format!(
                "{prefix}[1].familia: gpt-astra ya tiene otra autorización en esta ejecución\n"
            ),
        ),
    ] {
        assert_eq!(
            orq.record_rejected("ejecucion", execution(authorizations)),
            message
        );
    }
    assert_eq!(orq.count("ejecuciones"), 0);
    assert_eq!(orq.count("autorizaciones_ejecucion"), 0);
}

#[test]
fn registered_authorizations_never_change_once_recorded() {
    let orq = Orq::new();
    let execution = |id: &str, authorizations: Option<Value>| {
        let mut data = json!({"id": id, "orquestador_proveedor": "sim", "orquestador_modelo": "a"});
        if let Some(authorizations) = authorizations {
            data["autorizaciones"] = authorizations;
        }
        data
    };
    let granted = json!([
        {"familia": "gpt-astra", "tareas": ["T2", "T1"], "max_lanzamientos": 2},
        {"familia": "claude-fable"}
    ]);
    orq.record("ejecucion", execution("E1", Some(granted)));
    for same in [
        None,
        Some(json!([
            {"familia": "claude-fable", "max_lanzamientos": null},
            {"familia": "gpt-astra", "tareas": ["T1", "T2"], "max_lanzamientos": 2}
        ])),
    ] {
        assert_eq!(
            orq.record("ejecucion", execution("E1", same)),
            json!({"ejecucion_id": "E1"})
        );
    }
    let other = "error: la ejecución E1 ya existe con otras autorizaciones\n";
    for different in [
        json!([]),
        json!([{"familia": "claude-fable"}]),
        json!([{"familia": "claude-fable"}, {"familia": "gpt-astra", "tareas": ["T1", "T2"]}]),
        json!([
            {"familia": "claude-fable"},
            {"familia": "gpt-astra", "tareas": ["T1", "T2", "T3"], "max_lanzamientos": 2}
        ]),
        json!([
            {"familia": "claude-fable"},
            {"familia": "gemini-carbon"},
            {"familia": "gpt-astra", "tareas": ["T1", "T2"], "max_lanzamientos": 2}
        ]),
    ] {
        assert_eq!(
            orq.record_rejected("ejecucion", execution("E1", Some(different))),
            other
        );
    }
    orq.record("ejecucion", execution("E2", None));
    orq.record("ejecucion", execution("E2", Some(json!([]))));
    assert_eq!(
        orq.record_rejected(
            "ejecucion",
            execution("E2", Some(json!([{"familia": "gpt-astra"}])))
        ),
        "error: la ejecución E2 ya existe con otras autorizaciones\n"
    );
    assert_eq!(orq.count("autorizaciones_ejecucion"), 2);
}

#[test]
fn a_night_authorization_covers_only_its_tasks_and_launch_limit() {
    let orq = Orq::new();
    orq.authorized_execution(
        "E1",
        "noche",
        json!([{"familia": "gpt-astra", "tareas": ["T1"], "max_lanzamientos": 2}]),
    );
    let (stdout, chosen) = orq.selected("E1", &["--excluir", "sim/a"]);
    assert_eq!(chosen["elegido"]["modelo"], "b");
    assert!(
        stdout.contains("\"autorizacion_pendiente\": null,\n  \"autorizacion_id\": 1,\n"),
        "{stdout}"
    );
    assert!(chosen.get("requiere_confirmacion_lanzamiento").is_none());
    let (_, forced) = orq.selected("E1", &["--forzar", "sim/b", "--motivo", "prueba"]);
    assert_eq!(forced["autorizacion_id"], 1);

    let other_task = orq.select_task("E1", "T2", &["--excluir", "sim/a"]);
    let other_task: Value = serde_json::from_str(text(&other_task.stdout)).unwrap();
    assert_eq!(other_task["elegido"], Value::Null);
    assert_eq!(
        excluded(&other_task, "sim/b"),
        &json!(format!("modo noche: {CONFIRMATION}"))
    );
    assert_eq!(
        text(&orq.task_assignment("E1", "T2", "b").stderr),
        night_error(CONFIRMATION)
    );

    let first = assigned(&orq.task_assignment("E1", "T1", "b"));
    assert_eq!(orq.stored_authorization(&first), json!(1));
    for verb in ["comando", "lanzar"] {
        let output = orq.launch_run(verb, "b", Some(&first.to_string()));
        assert!(output.status.success(), "{verb}: {}", text(&output.stderr));
    }
    let second = assigned(&orq.task_assignment("E1", "T1", "b"));
    assert_eq!(orq.stored_authorization(&second), json!(1));
    let output = orq.launch_run("comando", "b", Some(&second.to_string()));
    assert!(output.status.success(), "{}", text(&output.stderr));

    let exhausted = "la autorización 1 de gpt-astra ya agotó sus 2 lanzamientos";
    let third = orq.task_assignment("E1", "T1", "b");
    assert_eq!(third.status.code(), Some(2));
    assert_eq!(text(&third.stderr), night_error(exhausted));
    let (_, after) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&after, "sim/b"),
        &json!(format!("modo noche: {exhausted}"))
    );
    let plain = assigned(&orq.task_assignment("E1", "T1", "a"));
    assert_eq!(orq.stored_authorization(&plain), Value::Null);
    let output = orq.launch_run("comando", "b", Some(&plain.to_string()));
    assert_eq!(text(&output.stderr), night_error(CONFIRMATION));
    assert_eq!(orq.count("asignaciones"), 3);
}

#[test]
fn concurrent_assignments_never_exceed_the_launch_limit() {
    let orq = Orq::new();
    orq.authorized_execution(
        "E1",
        "noche",
        json!([{"familia": "gpt-astra", "max_lanzamientos": 1}]),
    );
    let outputs: Vec<Output> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| orq.task_assignment("E1", "T1", "b")))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let accepted = outputs
        .iter()
        .filter(|output| output.status.success())
        .count();
    assert_eq!(accepted, 1);
    assert_eq!(orq.count("asignaciones"), 1);
}

#[test]
fn a_normal_authorization_replaces_the_launch_confirmation() {
    let orq = Orq::new();
    orq.authorized_execution("E2", "normal", json!([{"familia": "gpt-astra"}]));
    orq.authorized_execution("E3", "normal", json!([]));
    let (_, covered) = orq.selected("E2", &["--forzar", "sim/b", "--motivo", "prueba"]);
    assert!(covered.get("requiere_confirmacion_lanzamiento").is_none());
    assert_eq!(covered["autorizacion_id"], 1);
    assert!(
        !covered["explicacion"]
            .as_str()
            .unwrap()
            .contains("Confirmación:")
    );
    let (_, uncovered) = orq.selected("E3", &["--forzar", "sim/b", "--motivo", "prueba"]);
    assert_eq!(uncovered["requiere_confirmacion_lanzamiento"], true);
    assert!(uncovered.get("autorizacion_id").is_none());

    let covered = assigned(&orq.task_assignment("E2", "T2", "b"));
    assert_eq!(orq.stored_authorization(&covered), json!(1));
    let mut forged = assignment_data("E3", "b");
    forged["autorizacion_id"] = json!(1);
    let forged = orq.record("asignacion", forged)["asignacion_id"].clone();
    assert_eq!(orq.stored_authorization(&forged), Value::Null);
    let plain = assigned(&orq.task_assignment("E2", "T1", "a"));
    assert_eq!(orq.stored_authorization(&plain), Value::Null);
}

#[test]
fn a_forged_authorization_id_does_not_open_the_night_barrier() {
    let orq = Orq::new();
    orq.authorized_execution("E1", "noche", json!([]));
    orq.authorized_execution("E2", "normal", json!([{"familia": "gpt-astra"}]));
    let mut forged = assignment_data("E1", "b");
    forged["autorizacion_id"] = json!(1);
    assert_eq!(
        orq.record_rejected("asignacion", forged),
        night_error(CONFIRMATION)
    );
    assert_eq!(orq.count("asignaciones"), 0);
}

#[test]
fn a_night_assignment_launches_once_and_only_its_own_model() {
    let orq = Orq::new();
    orq.authorized_execution(
        "E1",
        "noche",
        json!([{"familia": "gpt-astra", "tareas": ["T1"], "max_lanzamientos": 1}]),
    );
    let first = assigned(&orq.task_assignment("E1", "T1", "b")).to_string();
    let output = orq.launch_run("comando", "a", Some(&first));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        night_error("la asignación 1 es de sim/b y no de sim/a")
    );

    let output = orq.launch_run("lanzar", "b", Some(&first));
    assert!(output.status.success(), "{}", text(&output.stderr));
    let finished = orq.launch_state(&first);
    assert_eq!(finished[0], "terminado");
    let reused = format!("la asignación {first} ya se lanzó o está cerrada");
    for model in ["b", "a"] {
        let output = orq.launch_run("lanzar", model, Some(&first));
        assert_eq!(output.status.code(), Some(2), "{model}");
        assert_eq!(text(&output.stderr), night_error(&reused), "{model}");
        assert_eq!(orq.launch_state(&first), finished, "{model}");
    }
    let output = orq.launch_run("comando", "b", Some(&first));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stderr), night_error(&reused));

    let mut running = assignment_data("E1", "a");
    running["pid"] = json!(4242);
    let running = History::open(&orq.db())
        .unwrap()
        .record_assignment(&row(running))
        .unwrap()
        .to_string();
    let output = orq.launch_run("lanzar", "a", Some(&running));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        night_error(&format!(
            "la asignación {running} ya se lanzó o está cerrada"
        ))
    );
    assert_eq!(orq.launch_state(&running), json!(["lanzado", 4242, null]));

    let other = orq.unchecked_assignment("E1", "c");
    let output = orq.launch_run("lanzar", "a", Some(&other));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        night_error(&format!("la asignación {other} es de sim/c y no de sim/a"))
    );
    assert_eq!(orq.launch_state(&other)[0], "fallido");
}

#[test]
fn an_assignment_never_borrows_another_execution_authorization() {
    let orq = Orq::new();
    orq.authorized_execution("E1", "noche", json!([]));
    orq.authorized_execution("E2", "normal", json!([{"familia": "gpt-astra"}]));
    let borrowed = orq.unchecked_assignment("E1", "b");
    rusqlite::Connection::open(orq.db())
        .unwrap()
        .execute(
            "UPDATE asignaciones SET autorizacion_id=1 WHERE id=?",
            [borrowed.parse::<i64>().unwrap()],
        )
        .unwrap();
    let output = orq.launch_run("comando", "b", Some(&borrowed));
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stderr), night_error(CONFIRMATION));
}

#[test]
fn an_assignment_checks_the_mode_stored_when_it_writes() {
    let orq = Orq::new();
    orq.execution("E0", None);
    let writer = rusqlite::Connection::open(orq.db()).unwrap();
    writer.busy_timeout(Duration::from_secs(30)).unwrap();
    writer
        .execute_batch(
            "BEGIN IMMEDIATE; \
             INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo, modo) \
             VALUES ('E1', '2026-12-21T00:00:00Z', 'sim', 'a', 'noche'); \
             INSERT INTO tareas (ejecucion_id, id, rol, categorias, complejidad, criticidad) \
             VALUES ('E1', 'T1', 'implementacion', '[\"testing\"]', 2, 'media');",
        )
        .unwrap();
    let data = assignment_data("E1", "c").to_string();
    let pending = orq
        .command(&["registrar", "asignacion", "--datos", &data])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    writer.execute_batch("COMMIT").unwrap();
    let output = pending.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stdout));
    let changed = "error: el modo de la ejecución E1 cambió durante el registro; repite\n";
    assert!(
        [changed.to_owned(), night_error(UNTESTED)].contains(&text(&output.stderr).to_owned()),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(orq.count("asignaciones"), 0);
}

#[test]
fn another_configuration_cannot_skip_a_ban_on_the_installed_version_at_night() {
    let orq = Orq::new();
    orq.edit_models(|models| models[2]["version"] = json!("1"));
    orq.install_data();
    orq.night();
    orq.execution("E2", None);
    assert_eq!(orq.assignment("E2", "c"), json!(1));
    let mut installed = assignment_data("E2", "c");
    installed["version_modelo"] = json!("2");
    History::open(&orq.db())
        .unwrap()
        .record_assignment(&row(installed))
        .unwrap();
    rusqlite::Connection::open(orq.db())
        .unwrap()
        .execute(
            "INSERT INTO autorizaciones_modelos (proveedor, modelo, version_modelo, estado, fecha, motivo) \
             VALUES ('sim', 'c', '2', 'baneado', '2026-12-21T00:00:00Z', 'falla')",
            [],
        )
        .unwrap();
    let banned = "sim/c está baneado por el usuario: falla";
    let (_, selection) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&selection, "sim/c"),
        &json!(format!("modo noche: {banned}"))
    );
    assert_eq!(
        orq.record_rejected("asignacion", assignment_data("E1", "c")),
        night_error(banned)
    );
    let unchecked = orq.unchecked_assignment("E1", "c");
    for verb in ["comando", "lanzar"] {
        let output = orq.launch_run(verb, "c", Some(&unchecked));
        assert_eq!(output.status.code(), Some(2), "{verb}");
        assert_eq!(text(&output.stderr), night_error(banned), "{verb}");
    }
}

#[test]
fn another_configuration_cannot_downgrade_the_installed_version_at_night() {
    let orq = Orq::new();
    orq.edit_models(|models| models[2]["version"] = json!("1"));
    orq.install_data();
    orq.night();
    orq.execution("E2", None);
    assert_eq!(orq.assignment("E2", "c"), json!(1));
    let (_, selection) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&selection, "sim/c"),
        &json!(format!("modo noche: {UNTESTED}"))
    );
    let forced = orq.select("E1", &["--forzar", "sim/c", "--motivo", "prueba"]);
    assert_eq!(text(&forced.stderr), night_error(UNTESTED));
    assert_eq!(
        orq.record_rejected("asignacion", assignment_data("E1", "c")),
        night_error(UNTESTED)
    );
    let unchecked = orq.unchecked_assignment("E1", "c");
    for verb in ["comando", "lanzar"] {
        let output = orq.launch_run(verb, "c", Some(&unchecked));
        assert_eq!(output.status.code(), Some(2), "{verb}");
        assert_eq!(text(&output.stderr), night_error(UNTESTED), "{verb}");
    }
}

#[test]
fn another_configuration_cannot_reach_an_installed_model_through_an_alias() {
    let orq = Orq::new();
    orq.edit_models(|models| models[0]["alias"] = json!("c"));
    orq.night();
    assert_eq!(
        orq.record("asignacion", assignment_data("E1", "c")),
        json!({"asignacion_id": 1})
    );
    assert_eq!(orq.stored_models(), json!([["a", "1", "a"]]));

    orq.install_data();
    assert_eq!(
        orq.record_rejected("asignacion", assignment_data("E1", "c")),
        night_error(UNTESTED)
    );

    orq.edit_models(|models| {
        models[0].as_object_mut().unwrap().remove("alias");
        models[2]["alias"] = json!("b");
    });
    orq.authorize("b");
    orq.authorize("c");
    let (_, selection) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&selection, "sim/c"),
        &json!(format!("modo noche: {CONFIRMATION}"))
    );
    assert_eq!(
        orq.record_rejected("asignacion", assignment_data("E1", "c")),
        night_error(CONFIRMATION)
    );
    assert_eq!(orq.count("asignaciones"), 1);
}

#[test]
fn a_night_assignment_stores_the_configured_identity() {
    let orq = Orq::new();
    orq.night();
    for (key, value, message) in [
        (
            "version_modelo",
            json!("2"),
            "error: asignacion.version_modelo: 2 no coincide con la configuración de sim/a (1)\n",
        ),
        (
            "familia",
            json!("otra"),
            "error: asignacion.familia: otra no coincide con la configuración de sim/a (a)\n",
        ),
    ] {
        let mut data = assignment_data("E1", "a");
        data[key] = value;
        assert_eq!(orq.record_rejected("asignacion", data), message);
    }
    let mut same = assignment_data("E1", "a");
    same["version_modelo"] = json!("1");
    same["familia"] = Value::Null;
    orq.record("asignacion", same);
    assert_eq!(orq.stored_models(), json!([["a", "1", "a"]]));
}

#[test]
fn a_renamed_family_cannot_use_the_authorization_of_its_new_name() {
    let orq = Orq::with_family("claude-fable");
    orq.install_data();
    orq.authorized_execution("E1", "noche", json!([{"familia": "claude-fable"}]));
    let fable = "la familia claude-fable requiere confirmación del usuario en cada lanzamiento";
    let (_, selection) = orq.selected("E1", &[]);
    assert_eq!(
        excluded(&selection, "sim/b"),
        &json!(format!("modo noche: {fable}"))
    );
    assert_eq!(
        text(&orq.task_assignment("E1", "T1", "b").stderr),
        night_error(fable)
    );
    let unchecked = orq.unchecked_assignment("E1", "b");
    let output = orq.launch_run("comando", "b", Some(&unchecked));
    assert_eq!(text(&output.stderr), night_error(fable));
    assert_eq!(orq.count("asignaciones"), 1);
}

#[test]
fn an_assignment_covered_for_one_family_does_not_launch_another() {
    let orq = Orq::new();
    orq.edit_models(|models| models[2]["familia"] = json!("claude-fable"));
    orq.authorized_execution("E1", "noche", json!([{"familia": "claude-fable"}]));
    orq.authorize("c");
    let fable = assigned(&orq.task_assignment("E1", "T1", "c"));
    assert_eq!(orq.stored_authorization(&fable), json!(1));
    for verb in ["comando", "lanzar"] {
        let output = orq.launch_run(verb, "b", Some(&fable.to_string()));
        assert_eq!(output.status.code(), Some(2), "{verb}");
        assert_eq!(text(&output.stderr), night_error(CONFIRMATION), "{verb}");
    }
    assert!(!orq.path("lanzamiento").exists());
}

#[test]
fn a_normal_selection_assigns_under_an_authorization_until_its_limit() {
    let orq = Orq::new();
    orq.authorized_execution(
        "E2",
        "normal",
        json!([{"familia": "gpt-astra", "tareas": ["T1"], "max_lanzamientos": 1}]),
    );
    let forced = ["--forzar", "sim/b", "--motivo", "prueba", "--asignar"];
    let select = |task: &str| {
        let output = orq.select_task("E2", task, &forced);
        assert!(output.status.success(), "{}", text(&output.stderr));
        serde_json::from_str::<Value>(text(&output.stdout)).unwrap()
    };
    let first = select("T1");
    assert_eq!(first["autorizacion_id"], 1);
    assert!(first.get("requiere_confirmacion_lanzamiento").is_none());
    assert_eq!(first["asignacion_id"], 1);
    assert!(first.get("motivo_sin_asignar").is_none());
    assert_eq!(orq.stored_authorization(&first["asignacion_id"]), json!(1));

    for task in ["T1", "T2"] {
        let pending = select(task);
        assert_eq!(pending["requiere_confirmacion_lanzamiento"], true, "{task}");
        assert!(pending.get("autorizacion_id").is_none(), "{task}");
        assert_eq!(pending["asignacion_id"], Value::Null, "{task}");
        assert_eq!(
            pending["motivo_sin_asignar"], "confirmación por lanzamiento pendiente",
            "{task}"
        );
    }
    assert_eq!(orq.count("asignaciones"), 1);
    let history = orq.json(&["historial", "--ejecucion", "E2", "--json"]);
    assert_eq!(history["autorizaciones"][0]["lanzamientos"], 1);
}

#[test]
fn authorizations_show_in_history_and_metrics() {
    let orq = Orq::new();
    orq.authorized_execution(
        "E1",
        "normal",
        json!([
            {"familia": "gpt-astra", "tareas": ["T1"], "max_lanzamientos": 2},
            {"familia": "claude-fable"}
        ]),
    );
    orq.authorized_execution("E2", "normal", json!([]));
    let covered = assigned(&orq.task_assignment("E1", "T1", "b"));
    assigned(&orq.task_assignment("E1", "T2", "a"));
    assigned(&orq.task_assignment("E2", "T1", "b"));

    let all = orq.json(&["historial", "--json"]);
    let rows = all.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        let expected = (row["id"] == covered).then(|| json!(2));
        assert_eq!(row.get("autorizacion_id").cloned(), expected, "{row}");
    }
    let authorizations = json!([
        {"id": 1, "familia": "claude-fable", "tareas": null, "max_lanzamientos": null,
         "lanzamientos": 0},
        {"id": 2, "familia": "gpt-astra", "tareas": ["T1"], "max_lanzamientos": 2,
         "lanzamientos": 1}
    ]);
    let first = orq.json(&["historial", "--ejecucion", "E1", "--json"]);
    assert_eq!(first["autorizaciones"], authorizations);
    let assignments = first["asignaciones"].as_array().unwrap();
    assert_eq!(assignments.len(), 2);
    assert!(assignments.iter().all(|row| row["ejecucion_id"] == "E1"));
    let second = orq.json(&["historial", "--ejecucion", "E2", "--json"]);
    assert_eq!(second.as_object().unwrap().len(), 1);
    assert_eq!(second["asignaciones"].as_array().unwrap().len(), 1);
    assert_eq!(second["asignaciones"][0]["ejecucion_id"], "E2");

    let text = orq.stdout(&["historial", "--ejecucion", "E1"]);
    assert!(
        text.starts_with(
            "id  ejecucion_id  tarea_id  intento  proveedor  modelo  esfuerzo  estado   \
             causa_fallo  exploracion  autorizacion_id  confianza"
        ),
        "{text}"
    );
    assert!(
        text.ends_with(
            "\n\nautorización 1: claude-fable para toda la ejecución; lanzamientos: 0\
             \n\nautorización 2: gpt-astra para T1; lanzamientos: 1 de 2\n"
        ),
        "{text}"
    );
    let plain = orq.stdout(&["historial", "--ejecucion", "E2"]);
    assert!(!plain.contains("autoriza"), "{plain}");
    assert!(!plain.contains("E1"), "{plain}");

    let metrics = orq.json(&["metricas", "--json"]);
    assert_eq!(metrics["total"]["lanzamientos_autorizados"], 1);
    assert_eq!(metrics["ejecuciones"][0]["autorizaciones"], authorizations);
    assert!(metrics["ejecuciones"][1].get("autorizaciones").is_none());
    let only_second = orq.json(&["metricas", "--ejecucion", "E2", "--json"]);
    assert!(
        only_second["total"]
            .get("lanzamientos_autorizados")
            .is_none()
    );
    assert!(
        only_second["ejecuciones"][0]
            .get("autorizaciones")
            .is_none()
    );
    assert!(
        orq.stdout(&["metricas"])
            .ends_with("\nlanzamientos autorizados: 1\n")
    );
    assert!(
        !orq.stdout(&["metricas", "--ejecucion", "E2"])
            .contains("autorizados")
    );
}

fn bare_orq(data_dir: &Path, args: &[&str]) -> Output {
    support::clean_orq_command()
        .env("ORQ_DATA_DIR", data_dir)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn wait_check_prints_one_ordered_line_without_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let far = (Local::now() + TimeDelta::hours(12))
        .format("%H:%M")
        .to_string();
    let output = bare_orq(dir.path(), &["esperar", "--hasta", &far, "--comprobar"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert_eq!(stdout.matches('\n').count(), 1);
    assert!(stdout.ends_with("}\n"));
    let keys: Vec<usize> = [
        "{\"hasta\":\"",
        "\",\"hasta_local\":\"",
        "\",\"esperado_s\":",
    ]
    .iter()
    .map(|key| stdout.find(key).unwrap())
    .collect();
    assert!(
        keys[0] == 0 && keys[0] < keys[1] && keys[1] < keys[2],
        "{stdout}"
    );
    let plan: Value = serde_json::from_str(stdout).unwrap();
    assert!(plan["hasta"].as_str().unwrap().ends_with("+00:00"));
    let expected = plan["esperado_s"].as_i64().unwrap();
    assert!((1..=90_000).contains(&expected), "{stdout}");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn wait_rejects_invalid_past_and_distant_times() {
    let dir = tempfile::tempdir().unwrap();
    for (value, message) in [
        (
            "25:00",
            "error: hora no válida: 25:00; usa HH:MM o una fecha y hora ISO 8601\n",
        ),
        (
            "2020-01-01T00:00Z",
            "error: la hora 2020-01-01T00:00Z ya ha pasado\n",
        ),
        (
            "2099-01-01T00:00:00+01:00",
            "error: la hora 2099-01-01T00:00:00+01:00 está a más de 7 días\n",
        ),
    ] {
        for extra in [&["--comprobar"][..], &[]] {
            let mut args = vec!["esperar", "--hasta", value];
            args.extend(extra);
            let output = bare_orq(dir.path(), &args);
            assert_eq!(output.status.code(), Some(2), "{value}");
            assert_eq!(text(&output.stdout), "");
            assert_eq!(text(&output.stderr), message);
        }
    }
}

#[test]
fn wait_returns_at_the_requested_local_time() {
    let dir = tempfile::tempdir().unwrap();
    let target = (Local::now() + TimeDelta::seconds(3))
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string();
    let started = Instant::now();
    let output = bare_orq(dir.path(), &["esperar", "--hasta", &target]);
    let elapsed = started.elapsed();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(elapsed >= Duration::from_secs(2), "{elapsed:?}");
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
    let plan: Value = serde_json::from_str(text(&output.stdout)).unwrap();
    assert!((1..=3).contains(&plan["esperado_s"].as_i64().unwrap()));
    assert!(plan["hasta_local"].as_str().unwrap().starts_with(&target));
}

#[test]
fn awake_needs_an_existing_execution_and_ends_when_it_is_closed() {
    let orq = Orq::new();
    assert_eq!(
        orq.rejected(&["despierto", "--ejecucion", "X"]),
        "error: no existe la ejecución X\n"
    );
    orq.execution("E3", None);
    orq.record("fin-ejecucion", json!({"id": "E3"}));
    assert_eq!(
        orq.stdout(&["despierto", "--ejecucion", "E3", "--max-horas", "1"]),
        "{\"ejecucion\":\"E3\",\"motivo\":\"fin_ejecucion\",\"despierto_s\":0}\n"
    );
    for hours in ["0", "49", "x"] {
        let output = orq.run(&["despierto", "--ejecucion", "E3", "--max-horas", hours]);
        assert_eq!(output.status.code(), Some(2), "{hours}");
        assert!(
            text(&output.stderr).starts_with(&format!(
                "error: valor no válido '{hours}' para '--max-horas"
            )),
            "{}",
            text(&output.stderr)
        );
    }
}
