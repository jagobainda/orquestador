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

    fn select(&self, execution: &str, extra: &[&str]) -> Output {
        let task = json!({"id": "T1", "rol": "implementacion", "categorias": ["testing"],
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
    for (data, reason) in [
        (assignment_data("E1", "b"), CONFIRMATION),
        (
            json!({"ejecucion_id": "E1", "tarea_id": "T1", "proveedor": "sim", "modelo": "b",
                   "familia": "otra", "adaptador": "simulado"}),
            CONFIRMATION,
        ),
        (assignment_data("E1", "c"), UNTESTED),
    ] {
        assert_eq!(orq.record_rejected("asignacion", data), night_error(reason));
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
        night_error(UNTESTED)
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
    let assignment = orq.unchecked_assignment("E1", "a");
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
