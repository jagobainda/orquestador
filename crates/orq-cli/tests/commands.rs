use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::{Value, json};
use tempfile::TempDir;

const FAKE_NAMES: [&str; 3] = ["codex", "claude", "kimi"];
const RESPONSES_ENV: &str = "ORQ_A13_RESPUESTAS";
const RUN_ID: &str = "6f1d3c1e-5b7a-4c2d-9e8f-0a1b2c3d4e5f";

#[derive(Deserialize)]
struct Case {
    #[serde(rename = "nombre")]
    name: String,
    args: Vec<String>,
    stdin: Option<String>,
    #[serde(rename = "antes", default)]
    before: Vec<String>,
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
    config: PathBuf,
    policy: PathBuf,
}

impl Orq {
    fn new() -> Self {
        let orq = Self {
            dir: tempfile::tempdir().unwrap(),
            config: fixture("proveedores.json"),
            policy: selection_policy(),
        };
        for dir in ["bin", "d", "homes", "respuestas"] {
            fs::create_dir_all(orq.path(dir)).unwrap();
        }
        orq
    }

    fn installed() -> Self {
        let mut orq = Self::new();
        fs::create_dir_all(orq.root()).unwrap();
        let config = orq.root().join("proveedores.json");
        let policy = orq.root().join("politica.json");
        fs::copy(&orq.config, &config).unwrap();
        fs::copy(&orq.policy, &policy).unwrap();
        orq.config = config;
        orq.policy = policy;
        for name in FAKE_NAMES {
            let target = orq
                .path("bin")
                .join(format!("{name}{}", env::consts::EXE_SUFFIX));
            fs::copy(fake_cli(), target).unwrap();
        }
        orq
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn text_path(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }

    fn root(&self) -> PathBuf {
        self.path("datos")
    }

    fn respond(&self, name: &str, body: &str) {
        fs::write(self.path("respuestas").join(name), body).unwrap();
    }

    fn bare(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orq"));
        command.env_clear();
        for key in ["SYSTEMROOT", "PATHEXT", "TEMP", "TMP"] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "KIMI_CODE_HOME"] {
            command.env(key, self.path("homes"));
        }
        command
            .env("PATH", self.path("bin"))
            .env("ORQ_DATA_DIR", self.root())
            .env("ORQUESTADOR_HISTORICO", self.path("legado.sqlite3"))
            .env(RESPONSES_ENV, self.path("respuestas"));
        command
    }

    fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = self.bare();
        command
            .arg("--config")
            .arg(&self.config)
            .arg("--politica")
            .arg(&self.policy)
            .arg("--db")
            .arg(self.path("d").join("h.sqlite3"))
            .args(args);
        command
    }

    fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> Output {
        output(self.command(args), None)
    }

    fn json<S: AsRef<OsStr>>(&self, args: &[S]) -> Value {
        parse(&self.run(args))
    }

    fn fails<S: AsRef<OsStr>>(&self, args: &[S], code: i32) -> String {
        let output = self.run(args);
        assert_eq!(output.status.code(), Some(code), "{}", text(&output.stderr));
        text(&output.stderr)
    }

    fn capacity(&self) -> String {
        self.text_path("capacidad.json")
    }

    fn prepare_capacity(&self) {
        let capacity = self.capacity();
        self.json(&[
            "capacidad",
            "--orquestador",
            "claude/claude-opus-5-5",
            "--capacidad",
            &capacity,
        ]);
        for budget in ["codex-suscripcion", "claude-suscripcion"] {
            self.json(&[
                "cuota",
                "--presupuesto",
                budget,
                "--restante",
                "80",
                "--capacidad",
                &capacity,
            ]);
        }
    }

    fn record(&self, kind: &str, data: Value) -> Value {
        self.json(&["registrar", kind, "--datos", &data.to_string()])
    }

    fn write(&self, name: &str, body: &str) -> String {
        fs::write(self.path(name), body).unwrap();
        self.text_path(name)
    }
}

fn output(mut command: Command, stdin: Option<&str>) -> Output {
    let mut child = command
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

fn parse(output: &Output) -> Value {
    assert!(output.status.success(), "{}", text(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("commands")
        .join(name)
}

fn selection_policy() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("selection")
        .join("politica.json")
}

fn fake_cli() -> &'static Path {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("orq-commands-fake");
        fs::create_dir_all(&dir).unwrap();
        let executable = dir.join(format!("fake{}", env::consts::EXE_SUFFIX));
        let status = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition", "2024", "-o"])
            .arg(&executable)
            .arg(fixture("fake_cli.rs"))
            .status()
            .unwrap();
        assert!(status.success());
        executable
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn date_length(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let matches = |mask: &[u8], start: usize| {
        mask.iter().enumerate().all(|(index, expected)| {
            bytes.get(start + index).is_some_and(|byte| match expected {
                b'0' => byte.is_ascii_digit(),
                expected => byte == expected,
            })
        })
    };
    if !matches(b"0000-00-00T00:00:00", 0) {
        return None;
    }
    let mut end = 19;
    if bytes.get(end) == Some(&b'.') {
        let digits = bytes[end + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits > 0 {
            end += 1 + digits;
        }
    }
    matches(b"+00:00", end).then_some(end + 6)
}

fn normalized(raw: &[u8], dir: &str) -> String {
    let escaped = serde_json::to_string(dir).unwrap();
    let text = text(raw)
        .replace("\r\n", "\n")
        .replace(&escaped[1..escaped.len() - 1], "{dir}")
        .replace(dir, "{dir}");
    let mut result = String::new();
    let mut rest = text.as_str();
    while let Some(character) = rest.chars().next() {
        match date_length(rest) {
            Some(length) => {
                result.push_str("<fecha>");
                rest = &rest[length..];
            }
            None => {
                result.push(character);
                rest = &rest[character.len_utf8()..];
            }
        }
    }
    result
}

fn argument(values: &Value, flag: &str) -> String {
    let argv = values["argv"].as_array().unwrap();
    let index = argv.iter().position(|value| value == flag).unwrap();
    argv[index + 1].as_str().unwrap().to_owned()
}

#[test]
fn reproduces_python_outputs_byte_for_byte() {
    let orq = Orq::new();
    let dir = orq.text_path("d");
    let cases: Vec<Case> =
        serde_json::from_str(&fs::read_to_string(fixture("casos.json")).unwrap()).unwrap();
    let expected: Vec<Expected> =
        serde_json::from_str(&fs::read_to_string(fixture("python.json")).unwrap()).unwrap();
    assert_eq!(cases.len() + 1, expected.len());
    let with_dir = |args: &[String]| -> Vec<String> {
        args.iter().map(|arg| arg.replace("{dir}", &dir)).collect()
    };
    for (case, expected) in cases.iter().zip(&expected) {
        assert_eq!(case.name, expected.name);
        if !case.before.is_empty() {
            orq.run(&with_dir(&case.before));
        }
        let result = output(orq.command(&with_dir(&case.args)), case.stdin.as_deref());
        assert_eq!(
            result.status.code(),
            Some(expected.code),
            "{}: {}",
            case.name,
            text(&result.stderr)
        );
        assert_eq!(
            normalized(&result.stdout, &dir),
            expected.stdout,
            "{}",
            case.name
        );
        assert_eq!(
            normalized(&result.stderr, &dir),
            expected.stderr,
            "{}",
            case.name
        );
    }
    let capacity = fs::read(orq.path("d").join("cap").join("capacidad.json")).unwrap();
    let last = expected.last().unwrap();
    assert_eq!(last.name, "archivo capacidad");
    assert_eq!(normalized(&capacity, &dir), last.stdout);
}

#[test]
fn test_errores_de_configuracion_comprensibles() {
    let mut orq = Orq::new();
    orq.config = orq.path("malo.json");
    fs::write(
        &orq.config,
        r#"{"version_esquema": 1, "presupuestos": {}, "proveedores": ["#,
    )
    .unwrap();
    assert!(orq.fails(&["validar"], 2).contains("JSON no válido"));
}

#[test]
fn test_lanzador_rechaza_modelo_prohibido() {
    let orq = Orq::installed();
    let repo = orq.text_path("d");
    let rejected = |provider: &str, model: &str| {
        orq.fails(
            &[
                "comando",
                "--proveedor",
                provider,
                "--modelo",
                model,
                "--rol",
                "implementacion",
                "--repo",
                &repo,
            ],
            2,
        )
    };
    assert!(rejected("kimi", "kimi-code/k3").contains("prohibido"));
    assert!(rejected("antigravity", "gemini-3.7-flash").contains("prohibido"));
}

#[test]
fn test_kimi_exige_brief_por_archivo() {
    let orq = Orq::installed();
    let repo = orq.text_path("d");
    let base = [
        "comando",
        "--proveedor",
        "kimi",
        "--modelo",
        "kimi-code/k3.1-pro",
        "--rol",
        "implementacion",
        "--repo",
        &repo,
    ];
    assert!(orq.fails(&base, 2).contains("brief_ref"));
    let brief = orq.write("brief.md", "encargo");
    let mut args = base.to_vec();
    args.extend(["--brief-ref", &brief]);
    let command = orq.json(&args);
    assert_eq!(command["stdin"], "ignorado: brief por archivo");
    let agent_file = PathBuf::from(argument(&command, "--agent-file"));
    assert!(agent_file.starts_with(orq.root().join("resources")));
    assert!(argument(&command, "-p").contains(&brief));
}

#[test]
fn comando_codex_resuelve_el_ejecutable_y_usa_exec_json() {
    let orq = Orq::installed();
    let repo = orq.text_path("d");
    let base = [
        "comando",
        "--proveedor",
        "codex",
        "--modelo",
        "gpt-6.1-sol",
        "--rol",
        "implementacion",
        "--repo",
        &repo,
    ];
    let command = orq.json(&base);
    let argv = command["argv"].as_array().unwrap();
    let executable = PathBuf::from(argv[0].as_str().unwrap());
    assert_eq!(executable.parent(), Some(orq.path("bin").as_path()));
    assert_eq!(argv[1..3], [json!("exec"), json!("--json")]);
    assert!(!argv.contains(&json!("-o")));
    assert_eq!(command["stdin"], "brief");
    let report = orq.text_path("informe.md");
    let mut args = base.to_vec();
    args.extend(["--salida", &report]);
    assert_eq!(argument(&orq.json(&args), "-o"), report);
}

#[test]
fn test_lanzar_con_asignacion_cierra_y_avisa_huerfanas() {
    let orq = Orq::installed();
    orq.prepare_capacity();
    orq.record("ejecucion", json!({"id": "E3", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}));
    for id in ["T1", "T2"] {
        orq.record("tarea", json!({"ejecucion_id": "E3", "id": id, "rol": "implementacion",
                                   "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}));
    }
    let assignment = orq.record("asignacion", json!({"ejecucion_id": "E3", "tarea_id": "T1", "proveedor": "codex",
                                                     "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"}))["asignacion_id"]
        .as_i64()
        .unwrap();
    let brief = orq.write("b.md", "SALIDA=0\n");
    let report = orq.path("out.md");
    let meta = orq.json(&[
        "lanzar",
        "--proveedor",
        "codex",
        "--modelo",
        "gpt-6.1-sol",
        "--rol",
        "implementacion",
        "--repo",
        &orq.text_path("d"),
        "--salida",
        &report.display().to_string(),
        "--brief",
        &brief,
        "--meta",
        &orq.text_path("m.json"),
        "--asignacion",
        &assignment.to_string(),
    ]);
    assert_eq!(meta["asignacion_id"], assignment);
    assert_eq!(meta["estado"], "terminado");
    assert!(
        fs::read_to_string(report)
            .unwrap()
            .contains("Modelo: gpt-6.1-sol")
    );
    let history = orq.json(&["historial", "--json"]);
    assert_eq!(history[0]["estado"], "terminado");
    assert!(!history[0]["pid"].is_null());
    orq.record(
        "evaluacion",
        json!({"asignacion_id": assignment, "fuente": "objetiva", "confianza": 0.9,
                                    "resultado": "exito", "calidad": 0.9}),
    );

    orq.record("asignacion", json!({"ejecucion_id": "E3", "tarea_id": "T2", "proveedor": "codex",
                                    "modelo": "gpt-6.1-sol", "adaptador": "codex-cli", "pid": 999999999}));
    let task = orq.write("T2.json", r#"{"id": "T2", "rol": "implementacion", "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}"#);
    let selection = orq.json(&[
        "seleccionar",
        "--tarea",
        &task,
        "--capacidad",
        &orq.capacity(),
        "--ejecucion",
        "E3",
    ]);
    assert!(
        selection["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning.as_str().unwrap().contains("ya no existe") })
    );
    assert!(text(&orq.run(&["historial"]).stdout).contains("AVISO:"));
    assert_eq!(orq.json(&["historial", "--json"])[0]["proceso_vivo"], false);
}

#[test]
fn lanzar_fallido_devuelve_codigo_1_y_cierra_la_asignacion() {
    let orq = Orq::installed();
    orq.record("ejecucion", json!({"id": "E5", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}));
    orq.record("tarea", json!({"ejecucion_id": "E5", "id": "T1", "rol": "implementacion",
                               "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}));
    orq.record(
        "asignacion",
        json!({"ejecucion_id": "E5", "tarea_id": "T1", "proveedor": "codex",
                                    "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"}),
    );
    let brief = orq.write("b.md", "SALIDA=3\n");
    let output = orq.run(&[
        "lanzar",
        "--proveedor",
        "codex",
        "--modelo",
        "gpt-6.1-sol",
        "--rol",
        "implementacion",
        "--repo",
        &orq.text_path("d"),
        "--salida",
        &orq.text_path("out.md"),
        "--brief",
        &brief,
        "--meta",
        &orq.text_path("m.json"),
        "--asignacion",
        "1",
    ]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    let meta: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["codigo_salida"], 3);
    assert_eq!(orq.json(&["historial", "--json"])[0]["estado"], "fallido");
}

#[test]
fn test_autorizacion_primera_vez_y_baneo_en_cli() {
    let orq = Orq::installed();
    orq.json(&[
        "modelo",
        "banear",
        "--proveedor",
        "codex",
        "--modelo",
        "gpt-6.1-sol",
        "--motivo",
        "no usar",
    ]);
    let stderr = orq.fails(
        &[
            "comando",
            "--proveedor",
            "codex",
            "--modelo",
            "gpt-6.1-sol",
            "--rol",
            "implementacion",
            "--repo",
            &orq.text_path("d"),
            "--salida",
            &orq.text_path("out.md"),
        ],
        2,
    );
    assert!(stderr.contains("baneado"));
}

#[test]
fn test_excluir_repetible_y_errores_claros_registrar_asignacion() {
    let orq = Orq::installed();
    orq.record("ejecucion", json!({"id": "E4", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}));
    let assignment = json!({"ejecucion_id": "E4", "tarea_id": "SIN-REG", "proveedor": "codex",
                            "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"});
    let missing = orq.fails(
        &[
            "registrar",
            "asignacion",
            "--datos",
            &assignment.to_string(),
        ],
        2,
    );
    assert!(missing.contains("registra antes la tarea"));
    let mut escalated = assignment;
    escalated["escalado_desde"] = json!("no-num");
    let invalid = orq.fails(
        &["registrar", "asignacion", "--datos", &escalated.to_string()],
        2,
    );
    assert!(invalid.contains("escalado_desde es el ID de la asignación anterior"));
}

#[test]
fn test_modelo_pendientes_cli_y_comprobar_catalogo_version_nueva() {
    let orq = Orq::installed();
    orq.respond(
        "codex-model_list.json",
        r#"{"data": [{"id": "gpt-6.1-sol"}, {"id": "gpt-6.2-sol"}]}"#,
    );
    let capacity = orq.text_path("cap_cat.json");
    let check = orq.json(&["comprobar", "--catalogo", "--capacidad", &capacity]);
    assert_eq!(check["codex"]["codex-cli"]["ok"], true, "{check}");
    let new_version = &check["codex"]["versiones_nuevas"][0];
    assert_eq!(new_version["nueva"], "gpt-6.2-sol");
    assert!(
        new_version["sugerencia"]
            .as_str()
            .unwrap()
            .contains("modelo banear")
    );
    let saved: Value = serde_json::from_str(&fs::read_to_string(&capacity).unwrap()).unwrap();
    assert!(
        saved["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning.as_str().unwrap().contains("gpt-6.2-sol") })
    );
    let catalog = orq.json(&["modelos", "--proveedor", "codex"]);
    assert_eq!(catalog[1]["id"], "gpt-6.2-sol");
}

#[test]
fn test_codex_por_limit_id() {
    let orq = Orq::installed();
    orq.respond(
        "codex-account_rateLimits_read.json",
        r#"{"ordinaryUsageAllowed": true,
            "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 64, "windowDurationMins": 300, "resetsAt": 1793905712}},
            "rateLimitsByLimitId": {
              "codex": {"limitId": "codex", "rateLimitReachedType": null,
                        "primary": {"usedPercent": 64, "windowDurationMins": 300, "resetsAt": 1793905712},
                        "secondary": {"usedPercent": 19, "windowDurationMins": 10080, "resetsAt": 1794322515}},
              "codex-sol": {"limitId": "codex-sol", "rateLimitReachedType": null,
                            "primary": {"usedPercent": 92, "windowDurationMins": 1440, "resetsAt": 1794000000}}}}"#,
    );
    let quota = orq.json(&["cuota", "--proveedor", "codex"]);
    assert_eq!(
        quota["presupuestos"]["codex-suscripcion"]["restante_pct"], 36,
        "{quota}"
    );
    assert!(
        quota["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning.as_str().unwrap().contains("codex-sol") })
    );
    let cache: Value =
        serde_json::from_str(&fs::read_to_string(orq.root().join("capacity.json")).unwrap())
            .unwrap();
    assert_eq!(
        cache["presupuestos"]["codex-suscripcion"]["restante_pct"],
        36
    );
}

#[test]
fn test_claude_usage_report() {
    let orq = Orq::installed();
    let report = json!({"type": "assistant", "usage_report": {
        "session": {"total_cost_usd": 0},
        "rate_limits": {"limits": [
            {"kind": "session", "group": "session", "percent": 19, "resets_at": "2026-11-05T21:30:00+00:00",
             "scope": null, "severity": "normal", "is_active": true},
            {"kind": "weekly_all", "group": "weekly", "percent": 3, "resets_at": "2026-11-12T15:00:00+00:00",
             "scope": null, "severity": "normal", "is_active": false},
            {"kind": "weekly_model", "group": "weekly", "percent": 96, "resets_at": null, "scope": "opus",
             "severity": "warning", "is_active": false}],
            "extra_usage": {"is_enabled": true}}}});
    orq.respond("claude-usage.jsonl", &format!("no json\n{report}\n"));
    let quota = orq.json(&["cuota", "--proveedor", "claude"]);
    assert_eq!(
        quota["presupuestos"]["claude-suscripcion"]["restante_pct"],
        81
    );
    assert!(
        quota["avisos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning.as_str().unwrap().contains("opus") })
    );
}

#[test]
fn cuota_con_configuracion_explicita_no_toca_la_cache() {
    let orq = Orq::new();
    orq.json(&[
        "cuota",
        "--presupuesto",
        "codex-suscripcion",
        "--restante",
        "50",
    ]);
    assert!(!orq.root().join("capacity.json").exists());
}

#[test]
fn proveedor_activar_y_desactivar_persisten_en_la_configuracion() {
    let orq = Orq::installed();
    let disabled = orq.json(&["proveedor", "desactivar", "codex"]);
    assert_eq!(
        disabled,
        json!({"proveedor": "codex", "habilitado": false, "estado_verificacion": "verificado"})
    );
    let summary = orq.json(&["validar"]);
    let codex = summary["proveedores"]
        .as_array()
        .unwrap()
        .iter()
        .find(|provider| provider["proveedor"] == "codex")
        .unwrap()
        .clone();
    assert_eq!(codex["habilitado"], false);
    assert_eq!(
        orq.json(&["proveedor", "activar", "codex"])["habilitado"],
        true
    );
    let stored: Value = serde_json::from_str(&fs::read_to_string(&orq.config).unwrap()).unwrap();
    assert!(
        stored["proveedores"]
            .as_array()
            .unwrap()
            .iter()
            .any(|provider| { provider["id"] == "codex" && provider["habilitado"] == true })
    );
    assert!(
        orq.fails(&["proveedor", "activar", "nope"], 2)
            .contains("nope")
    );
}

#[test]
fn proveedor_sin_verificar_no_se_activa() {
    let orq = Orq::installed();
    let mut config: Value =
        serde_json::from_str(&fs::read_to_string(&orq.config).unwrap()).unwrap();
    for provider in config["proveedores"].as_array_mut().unwrap() {
        if provider["id"] == "kimi" {
            provider["habilitado"] = json!(false);
            provider["estado_verificacion"] = json!("pendiente");
        }
    }
    fs::write(&orq.config, config.to_string()).unwrap();
    let stderr = orq.fails(&["proveedor", "activar", "kimi"], 2);
    assert!(stderr.starts_with("error: "));
    let stored: Value = serde_json::from_str(&fs::read_to_string(&orq.config).unwrap()).unwrap();
    assert_eq!(stored, config);
}

#[test]
fn validar_plan_guarda_la_instantanea_de_la_ejecucion_alojada() {
    let orq = Orq::installed();
    let run_dir = orq.root().join("runs").join(RUN_ID);
    fs::create_dir_all(&run_dir).unwrap();
    let plan = json!({"tareas": [
        {"id": "P1", "fase": "pistas", "estado": "en_curso", "archivos": ["src/a.ts"]},
        {"id": "I1", "fase": "integracion", "estado": "pendiente", "archivos": ["src/a.ts"]}]});
    let hosted = |plan: &Value| {
        let mut command = orq.command(&["validar-plan", &plan.to_string()]);
        command
            .env("ORQ_APP_RUN_ID", RUN_ID)
            .env("ORQ_APP_RUN_DIR", &run_dir);
        output(command, None)
    };
    let result = hosted(&plan);
    assert!(result.status.success(), "{}", text(&result.stderr));
    let snapshot: Value =
        serde_json::from_str(&fs::read_to_string(run_dir.join("plan.json")).unwrap()).unwrap();
    assert!(snapshot["validatedAt"].as_str().unwrap().ends_with('Z'));
    assert_eq!(
        snapshot["tasks"],
        json!([{"id": "P1", "phase": "pistas", "files": ["src/a.ts"]},
               {"id": "I1", "phase": "integracion", "files": ["src/a.ts"]}])
    );
    fs::remove_file(run_dir.join("plan.json")).unwrap();
    let wildcard = json!({"tareas": [{"id": "P1", "fase": "pistas", "estado": "en_curso", "archivos": ["src/**"]}]});
    assert_eq!(hosted(&wildcard).status.code(), Some(1));
    assert!(!run_dir.join("plan.json").exists());
    orq.json(&["validar-plan", &plan.to_string()]);
    assert!(!run_dir.join("plan.json").exists());
}

#[test]
fn sin_configuracion_pide_migrar() {
    let orq = Orq::new();
    let mut command = orq.bare();
    command.arg("validar");
    let result = output(command, None);
    assert_eq!(result.status.code(), Some(1));
    let stderr = text(&result.stderr);
    assert!(stderr.starts_with("error: no hay configuración en "));
    assert!(stderr.contains("orq migrar --desde"));
}

#[test]
fn errores_de_argumentos_en_castellano() {
    let orq = Orq::new();
    let unexpected = output(orq.command(&["validar", "--nope"]), None);
    assert_eq!(unexpected.status.code(), Some(2));
    let stderr = text(&unexpected.stderr);
    assert!(
        stderr.starts_with("error: argumento inesperado '--nope'"),
        "{stderr}"
    );
    assert!(stderr.contains("Uso:"));
    assert!(!stderr.contains("Usage:"));
    let unknown = text(&output(orq.command(&["nope"]), None).stderr);
    assert!(
        unknown.starts_with("error: orden no reconocida 'nope'"),
        "{unknown}"
    );
    let invalid = text(&output(orq.command(&["comando", "--rol", "jefe"]), None).stderr);
    assert!(
        invalid.starts_with("error: valor no válido 'jefe' para '--rol"),
        "{invalid}"
    );
    assert!(invalid.contains("[valores posibles: "));
    let help = output(orq.command(&["--help"]), None);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stderr.is_empty());
}
