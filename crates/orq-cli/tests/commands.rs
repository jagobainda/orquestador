mod support;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use support::text;
use tempfile::TempDir;

const FAKE_NAMES: [&str; 4] = ["codex", "claude", "kimi", "agy"];
const RESPONSES_ENV: &str = "ORQ_A13_RESPUESTAS";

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
        let mut command = support::clean_orq_command();
        for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "KIMI_CODE_HOME"] {
            command.env(key, self.path("homes"));
        }
        command
            .env("PATH", self.path("bin"))
            .env("ORQ_DATA_DIR", self.root())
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
        text(&output.stderr).to_owned()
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

    fn change_provider(&self, id: &str, change: impl FnOnce(&mut Value)) -> Value {
        let mut config: Value =
            serde_json::from_str(&fs::read_to_string(&self.config).unwrap()).unwrap();
        let provider = config["proveedores"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|provider| provider["id"] == id)
            .unwrap();
        change(provider);
        fs::write(&self.config, config.to_string()).unwrap();
        config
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
    support::fixture("commands", name)
}

fn selection_policy() -> PathBuf {
    support::fixture("selection", "politica.json")
}

fn fake_cli() -> &'static Path {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| support::compile_fake("orq-commands-fake", "fake", &fixture("fake_cli.rs")))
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
fn matches_expected_outputs() {
    let orq = Orq::new();
    let dir = orq.text_path("d");
    let cases: Vec<Case> =
        serde_json::from_str(&fs::read_to_string(fixture("casos.json")).unwrap()).unwrap();
    let expected: Vec<Expected> =
        serde_json::from_str(&fs::read_to_string(fixture("esperado.json")).unwrap()).unwrap();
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
    let with_report = orq.json(&args);
    assert!(
        !with_report["argv"]
            .as_array()
            .unwrap()
            .contains(&json!("-o"))
    );
    assert!(
        !with_report["argv"]
            .as_array()
            .unwrap()
            .contains(&json!(report))
    );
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
fn check_reports_catalog_differences_in_order() {
    let orq = Orq::installed();
    let base = include_str!("commands/agy-models.tsv");
    orq.respond(
        "agy-models.tsv",
        &format!("{base}gemini-4-carbon-high\tGemini 4 Carbon (High)\ngemini-3.7-flash\tGemini 3.7 Flash\n"),
    );
    let capacity = orq.capacity();
    let check = orq.json(&["comprobar", "--catalogo", "--capacidad", &capacity]);
    let antigravity = check["antigravity"].as_object().unwrap();
    assert_eq!(antigravity["antigravity-cli"]["ok"], true);
    assert_eq!(
        antigravity["avisos_catalogo"],
        json!([
            {"tipo": "configurado_ausente", "modelo": "gemini-4-argon", "mensaje": "gemini-4-argon está habilitado en proveedores.json, pero el catálogo de esta sesión no lo ofrece: la selección lo excluye como no disponible"},
            {"tipo": "configurado_ausente", "modelo": "gemini-3.8-flash", "mensaje": "gemini-3.8-flash está habilitado en proveedores.json, pero el catálogo de esta sesión no lo ofrece: la selección lo excluye como no disponible"},
            {"tipo": "catalogo_sin_configurar", "modelo": "gemini-4-carbon", "mensaje": "gemini-4-carbon figura en el catálogo, pero no está en proveedores.json"}
        ])
    );
    let keys: Vec<_> = antigravity.keys().map(String::as_str).collect();
    assert_eq!(keys, ["antigravity-cli", "catalogo", "avisos_catalogo"]);
    for model in ["gemini-3.7-flash", "gemini-pro-orchestrator-neon"] {
        assert!(
            antigravity["catalogo"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == model)
        );
    }
    let saved: Value = serde_json::from_slice(&fs::read(capacity).unwrap()).unwrap();
    for model in ["gemini-4-argon", "gemini-3.8-flash"] {
        assert_eq!(
            saved["modelos"][format!("antigravity/{model}")],
            "no_disponible"
        );
    }

    let catalog = orq.json(&["modelos", "--proveedor", "antigravity"]);
    let ids: Vec<&str> = catalog
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "gemini-4-neon",
            "gemini-4-hydrogen",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
            "gemini-pro-orchestrator-neon",
            "gemini-4-carbon",
            "gemini-3.7-flash"
        ]
    );
    assert_eq!(catalog[5]["esfuerzos"], json!(["high"]));

    let no_flag = orq.json(&["comprobar"]);
    assert!(no_flag["antigravity"].get("avisos_catalogo").is_none());
    assert!(check["claude"].get("avisos_catalogo").is_none());

    orq.respond(
        "agy-models.tsv",
        &format!("{base}gemini-4-argon-high\tGemini 4 Argon (High)\ngemini-3.8-flash-high\tGemini 3.8 Flash (High)\n"),
    );
    let equal = orq.json(&["comprobar", "--catalogo"]);
    assert!(equal["antigravity"]["catalogo"].is_array());
    assert!(equal["antigravity"].get("avisos_catalogo").is_none());

    fs::remove_file(orq.path("respuestas/agy-models.tsv")).unwrap();
    let failed = orq.json(&["comprobar", "--catalogo"]);
    assert!(
        failed["antigravity"]["catalogo"]
            .as_str()
            .unwrap()
            .contains("agy models falló")
    );
    assert!(failed["antigravity"].get("avisos_catalogo").is_none());
}

#[test]
fn quota_reports_missing_antigravity_meter_only_for_current_automatic_reading() {
    let orq = Orq::installed();
    let body = include_str!("commands/agy-usage.jsonl");
    orq.respond("agy-usage.jsonl", body);
    let capacity = orq.capacity();
    let args = [
        "cuota",
        "--proveedor",
        "antigravity",
        "--capacidad",
        &capacity,
    ];
    let missing = orq.json(&args);
    let argon = &missing["presupuestos"]["antigravity-argon"];
    assert_eq!(argon.get("restante_pct"), Some(&Value::Null));
    assert_eq!(argon["ventanas"], json!([]));
    assert_eq!(
        missing["presupuestos"]["antigravity-gemini"]["restante_pct"],
        62.0
    );
    assert_eq!(
        missing["presupuestos"]["antigravity-3p"]["restante_pct"],
        90.0
    );
    assert_eq!(
        missing["avisos"],
        json!([
            "antigravity: el presupuesto antigravity-argon no coincide con ningún medidor de esta lectura (limit_id gemini-4-argon): restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id"
        ])
    );
    for path in [orq.path("capacidad.json"), orq.root().join("capacity.json")] {
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(&saved["presupuestos"]["antigravity-argon"], argon);
        assert!(
            saved
                .get("avisos")
                .is_none_or(|warnings| warnings == &json!([]))
        );
    }

    let manual = orq.json(&[
        "cuota",
        "--proveedor",
        "antigravity",
        "--presupuesto",
        "antigravity-argon",
        "--restante",
        "42",
        "--capacidad",
        &capacity,
    ]);
    assert_eq!(manual["lectura"]["restante_pct"], 42.0);
    assert_eq!(manual["avisos"], json!([]));

    let mut usage: Value = serde_json::from_str(body).unwrap();
    usage["command"]["data"]["groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": "Gemini 4 Argon", "buckets": [{"window": "weekly", "remaining_fraction": 0.85}]
        }));
    orq.respond("agy-usage.jsonl", &usage.to_string());
    let recovered = orq.json(&args);
    let argon = &recovered["presupuestos"]["antigravity-argon"];
    assert_eq!(argon["restante_pct"], 85.0);
    assert_eq!(argon["ventanas"][0]["id"], "gemini-4-argon:weekly");
    assert_eq!(recovered["avisos"], json!([]));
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
fn quota_reports_null_scope_for_missing_claude_meter() {
    let orq = Orq::installed();
    let report = json!({"type": "assistant", "usage_report": {
        "session": {"total_cost_usd": 0},
        "rate_limits": {"limits": [
            {"kind": "weekly_model", "group": "weekly", "percent": 20, "resets_at": null, "scope": "opus",
             "severity": "normal", "is_active": false}]}}});
    orq.respond("claude-usage.jsonl", &format!("{report}\n"));
    let quota = orq.json(&["cuota", "--proveedor", "claude"]);
    let budget = &quota["presupuestos"]["claude-suscripcion"];
    assert_eq!(budget.get("restante_pct"), Some(&Value::Null));
    assert_eq!(budget["ventanas"], json!([]));
    assert!(
        quota["avisos"].as_array().unwrap().contains(&json!(
            "claude: el presupuesto claude-suscripcion no coincide con ningún medidor de esta lectura (scope null): restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id"
        )),
        "{}",
        quota["avisos"]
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
    let config = orq.change_provider("kimi", |kimi| {
        kimi["habilitado"] = json!(false);
        kimi["estado_verificacion"] = json!("pendiente");
    });
    let stderr = orq.fails(&["proveedor", "activar", "kimi"], 2);
    assert!(stderr.starts_with("error: "));
    let stored: Value = serde_json::from_str(&fs::read_to_string(&orq.config).unwrap()).unwrap();
    assert_eq!(stored, config);
}

#[test]
fn sin_configuracion_indica_como_instalarla() {
    let orq = Orq::new();
    let mut command = orq.bare();
    command.arg("validar");
    let result = output(command, None);
    assert_eq!(result.status.code(), Some(1));
    let stderr = text(&result.stderr);
    assert_eq!(
        stderr,
        format!(
            "error: no hay configuración en {}; abre Orquestador Desktop para instalar la configuración inicial o copia ahí proveedores.json y politica.json\n",
            orq.root().display()
        )
    );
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
    let unknown = output(orq.command(&["nope"]), None);
    let unknown = text(&unknown.stderr);
    assert!(
        unknown.starts_with("error: orden no reconocida 'nope'"),
        "{unknown}"
    );
    let invalid = output(orq.command(&["comando", "--rol", "jefe"]), None);
    let invalid = text(&invalid.stderr);
    assert!(
        invalid.starts_with("error: valor no válido 'jefe' para '--rol"),
        "{invalid}"
    );
    assert!(invalid.contains("[valores posibles: "));
    let not_a_number = output(orq.command(&["historial", "--ultimos", "x"]), None);
    assert_eq!(not_a_number.status.code(), Some(2));
    let not_a_number = text(&not_a_number.stderr);
    assert!(
        not_a_number.starts_with("error: valor no válido 'x' para '--ultimos"),
        "{not_a_number}"
    );
    let without_command = output(orq.bare(), None);
    assert_eq!(without_command.status.code(), Some(2));
    let without_command = text(&without_command.stderr);
    assert_eq!(
        without_command,
        "error: 'orq' necesita una orden\n\nPara más información, prueba '--help'.\n"
    );
    let help = output(orq.command(&["--help"]), None);
    assert_eq!(help.status.code(), Some(0));
    assert!(help.stderr.is_empty());
}

fn add_dirs(command: &Value) -> Vec<String> {
    command["argv"]
        .as_array()
        .unwrap()
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn comando_solo_lectura_anade_raices_de_skills_solo_si_existen() {
    let orq = Orq::installed();
    let home = orq.path("fake-home");
    let scratch = orq.path("scratch");
    let extra = orq.path("extra");
    let brief = orq.write("kimi.brief.md", "encargo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&scratch).unwrap();
    fs::create_dir_all(&extra).unwrap();
    let run_with_home = |args: &[&str]| {
        let mut command = orq.command(args);
        command.env("USERPROFILE", &home).env("HOME", &home);
        parse(&output(command, None))
    };
    let repo = orq.text_path("d");
    let scratch_text = scratch.display().to_string();
    let extra_text = extra.display().to_string();
    let agy_args = [
        "comando",
        "--proveedor",
        "antigravity",
        "--modelo",
        "gemini-4-neon",
        "--rol",
        "revision",
        "--repo",
        &repo,
        "--scratch",
        &scratch_text,
        "--add-dir",
        &extra_text,
        "--solo-lectura",
    ];
    let kimi_args = [
        "comando",
        "--proveedor",
        "kimi",
        "--modelo",
        "kimi-code/k3.1-pro",
        "--rol",
        "revision",
        "--repo",
        &repo,
        "--scratch",
        &scratch_text,
        "--brief-ref",
        &brief,
        "--add-dir",
        &extra_text,
        "--solo-lectura",
    ];

    assert_eq!(
        add_dirs(&run_with_home(&agy_args)),
        [scratch_text.clone(), extra_text.clone()]
    );
    assert_eq!(
        add_dirs(&run_with_home(&kimi_args)),
        [scratch_text.clone(), extra_text.clone()]
    );

    let claude_skills = home.join(".claude").join("skills");
    let agents_skills = home.join(".agents").join("skills");
    fs::create_dir_all(&claude_skills).unwrap();
    fs::create_dir_all(&agents_skills).unwrap();
    let expected = [
        scratch_text.clone(),
        claude_skills.display().to_string(),
        agents_skills.display().to_string(),
        extra_text.clone(),
    ];
    assert_eq!(add_dirs(&run_with_home(&agy_args)), expected);
    assert_eq!(add_dirs(&run_with_home(&kimi_args)), expected);
}

#[test]
fn registrar_cierre_acepta_y_valida_tokens() {
    let orq = Orq::installed();
    orq.record(
        "ejecucion",
        json!({"id": "ET", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}),
    );
    orq.record(
        "tarea",
        json!({"ejecucion_id": "ET", "id": "T1", "rol": "implementacion",
               "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}),
    );
    let assignment = orq.record(
        "asignacion",
        json!({"ejecucion_id": "ET", "tarea_id": "T1", "proveedor": "codex",
               "modelo": "gpt-6.1-sol", "adaptador": "codex-cli"}),
    )["asignacion_id"]
        .as_i64()
        .unwrap();
    orq.record(
        "cierre",
        json!({
            "asignacion_id": assignment,
            "estado": "terminado",
            "aviso": "cuota",
            "tokens": {"total": 105147, "cache_leida": 919854, "pensamiento": 2025, "salida": 6260, "entrada": 98887}
        }),
    );
    let metrics: String = rusqlite::Connection::open(orq.path("d").join("h.sqlite3"))
        .unwrap()
        .query_row(
            "SELECT metricas FROM asignaciones WHERE id=?",
            [assignment],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&metrics).unwrap(),
        json!({
            "aviso": "cuota",
            "tokens": {
                "entrada": 98887,
                "salida": 6260,
                "pensamiento": 2025,
                "cache_leida": 919854,
                "total": 105147
            }
        })
    );
    for invalid in [
        json!({"entrada": -1}),
        json!({"entrada": "10"}),
        json!({"entrada": 1.5}),
        json!({"desconocida": 1}),
        json!({}),
        json!("texto"),
        json!(null),
    ] {
        let payload = json!({
            "asignacion_id": assignment,
            "estado": "terminado",
            "tokens": invalid
        });
        let stderr = orq.fails(&["registrar", "cierre", "--datos", &payload.to_string()], 2);
        assert!(stderr.contains("cierre.tokens"), "{invalid}: {stderr}");
    }
}

#[test]
fn registrar_evaluacion_rechaza_mismo_modelo_en_otro_proveedor() {
    let orq = Orq::installed();
    orq.record(
        "ejecucion",
        json!({"id": "ER", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}),
    );
    orq.record(
        "tarea",
        json!({"ejecucion_id": "ER", "id": "T1", "rol": "implementacion",
               "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}),
    );
    let assignment = orq.record(
        "asignacion",
        json!({"ejecucion_id": "ER", "tarea_id": "T1", "proveedor": "claude",
               "modelo": "claude-opus-5-5", "adaptador": "claude-cli"}),
    )["asignacion_id"]
        .as_i64()
        .unwrap();
    orq.record(
        "cierre",
        json!({"asignacion_id": assignment, "estado": "terminado"}),
    );
    let same = json!({
        "asignacion_id": assignment,
        "fuente": "revision",
        "evaluador": "antigravity/claude-opus-5-5",
        "confianza": 0.9,
        "resultado": "exito"
    });
    let stderr = orq.fails(
        &["registrar", "evaluacion", "--datos", &same.to_string()],
        2,
    );
    assert!(
        stderr
            .contains("una revisión del mismo modelo que implementó no cuenta como independiente"),
        "{stderr}"
    );
    let independent = json!({
        "asignacion_id": assignment,
        "fuente": "revision",
        "evaluador": "codex/gpt-6.1-sol",
        "confianza": 0.9,
        "resultado": "exito"
    });
    assert!(
        orq.record("evaluacion", independent)["evaluacion_id"]
            .as_i64()
            .is_some()
    );
}

#[test]
fn codex_comando_anade_skip_git_repo_check_solo_fuera_de_git() {
    let orq = Orq::installed();
    let plain = orq.path("sin-git");
    let repo = orq.path("con-git");
    let nested = repo.join("sub").join("dir");
    fs::create_dir_all(&plain).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(&nested).unwrap();
    let run = |dir: &Path| {
        orq.json(&[
            "comando",
            "--proveedor",
            "codex",
            "--modelo",
            "gpt-6.1-sol",
            "--rol",
            "implementacion",
            "--repo",
            &dir.display().to_string(),
        ])["argv"]
            .as_array()
            .unwrap()
            .clone()
    };
    assert!(run(&plain).contains(&json!("--skip-git-repo-check")));
    assert!(!run(&repo).contains(&json!("--skip-git-repo-check")));
    assert!(!run(&nested).contains(&json!("--skip-git-repo-check")));
}

#[test]
fn comprobar_y_cuota_sustituyen_avisos_previos_del_proveedor() {
    let orq = Orq::installed();
    let capacity = orq.capacity();
    fs::write(
        &capacity,
        json!({
            "modelos": {},
            "presupuestos": {},
            "avisos": [
                "codex: el catálogo ofrece gpt-6.2-sol (v6.2), viejo",
                "claude: medidor opus (scope/limit opus) sin presupuesto en proveedores.json: 98 % restante",
                "claude: medidor opus (scope/limit opus) sin presupuesto en proveedores.json: 93 % restante",
                "codex: medidor codex-sol:primary (scope/limit codex-sol) sin presupuesto en proveedores.json: 50 % restante",
                "aviso ajeno"
            ]
        })
        .to_string(),
    )
    .unwrap();
    orq.respond(
        "codex-model_list.json",
        r#"{"data": [{"id": "gpt-6.1-sol"}, {"id": "gpt-6.3-sol"}]}"#,
    );
    orq.json(&["comprobar", "--catalogo", "--capacidad", &capacity]);
    let saved: Value = serde_json::from_str(&fs::read_to_string(&capacity).unwrap()).unwrap();
    let warnings = saved["avisos"].as_array().unwrap();
    assert!(
        !warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("gpt-6.2-sol"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("gpt-6.3-sol"))
    );
    assert!(warnings.iter().any(|w| w == "aviso ajeno"));

    orq.respond(
        "codex-model_list.json",
        r#"{"data": [{"id": "gpt-6.1-sol"}]}"#,
    );
    orq.json(&["comprobar", "--catalogo", "--capacidad", &capacity]);
    let saved: Value = serde_json::from_str(&fs::read_to_string(&capacity).unwrap()).unwrap();
    let warnings = saved["avisos"].as_array().unwrap();
    assert!(!warnings.iter().any(|w| {
        w.as_str()
            .unwrap()
            .starts_with("codex: el catálogo ofrece ")
    }));
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().starts_with("codex: medidor "))
    );
    assert!(warnings.iter().any(|w| w == "aviso ajeno"));

    let report = json!({"type": "assistant", "usage_report": {
        "session": {"total_cost_usd": 0},
        "rate_limits": {"limits": [
            {"kind": "session", "group": "session", "percent": 19, "resets_at": "2026-11-05T21:30:00+00:00",
             "scope": null, "severity": "normal", "is_active": true},
            {"kind": "weekly_model", "group": "weekly", "percent": 15, "resets_at": null, "scope": "opus",
             "severity": "warning", "is_active": false}]}}});
    orq.respond("claude-usage.jsonl", &format!("{report}\n"));
    let quota = orq.json(&["cuota", "--proveedor", "claude", "--capacidad", &capacity]);
    let warnings = quota["avisos"].as_array().unwrap();
    let claude_meters: Vec<&str> = warnings
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.starts_with("claude: medidor "))
        .collect();
    assert_eq!(
        claude_meters,
        [
            "claude: medidor weekly_model (scope/limit opus) sin presupuesto en proveedores.json: 85 % restante"
        ]
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().starts_with("codex: medidor "))
    );
    assert!(warnings.iter().any(|w| w == "aviso ajeno"));
}

#[test]
fn cuota_manual_prevalece_sobre_el_proveedor_y_conserva_la_lectura() {
    let orq = Orq::new();
    let reading = orq.json(&[
        "cuota",
        "--proveedor",
        "inexistente",
        "--presupuesto",
        "codex-suscripcion",
        "--restante",
        "105.25",
        "--hora",
        "arbitraria",
    ]);
    let observation = json!({"restante_pct": 105.25, "bloqueado": false, "fuente": "manual: usuario",
                             "hora": "arbitraria", "ventanas": []});
    assert_eq!(
        reading,
        json!({"lectura": observation, "presupuestos": {"codex-suscripcion": observation}, "avisos": []})
    );
}

#[test]
fn cancelar_valida_la_configuracion_antes_de_escribir() {
    let orq = Orq::installed();
    let mut policy: Value =
        serde_json::from_str(&fs::read_to_string(&orq.policy).unwrap()).unwrap();
    policy["seleccion"]["peso_fuente"]["trabajador"] = json!(1);
    fs::write(&orq.policy, policy.to_string()).unwrap();
    let meta = orq.path("m.json");
    let stderr = orq.fails(&["cancelar", "--meta", &meta.display().to_string()], 2);
    assert_eq!(
        stderr,
        "Configuración no válida:\n  - seleccion.peso_fuente: debe definir usuario, objetiva, revision y orquestador\n"
    );
    assert!(!orq.path("m.cancelar").exists());
}

#[test]
fn comando_rechaza_add_dir_relativo() {
    let orq = Orq::installed();
    let relative = Path::new("relativo").join("sub");
    let stderr = orq.fails(
        &[
            "comando",
            "--proveedor",
            "claude",
            "--modelo",
            "opus",
            "--rol",
            "implementacion",
            "--orquestador",
            "claude",
            "--repo",
            &orq.text_path("d"),
            "--add-dir",
            &relative.display().to_string(),
        ],
        2,
    );
    assert_eq!(
        stderr,
        format!(
            "error: add_dir debe ser una ruta absoluta: {}\n",
            relative.display()
        )
    );
}

#[test]
fn solo_el_agente_nativo_no_tiene_cuota_ni_integracion_cli() {
    let orq = Orq::installed();
    orq.change_provider("claude", |claude| {
        claude["integraciones"]
            .as_array_mut()
            .unwrap()
            .retain(|integration| integration["adaptador"] == "claude-agent");
    });
    assert_eq!(
        orq.fails(&["cuota", "--proveedor", "claude"], 1),
        "claude: sin consulta automática verificada; usa --presupuesto/--restante con la lectura del panel\n"
    );
    let command = |orchestrator: Option<&str>| {
        let mut args = vec![
            "comando",
            "--proveedor",
            "claude",
            "--modelo",
            "opus",
            "--rol",
            "implementacion",
        ];
        args.extend(
            orchestrator
                .map(|orchestrator| ["--orquestador", orchestrator])
                .into_iter()
                .flatten(),
        );
        let repo = orq.text_path("d");
        args.extend(["--repo", &repo]);
        orq.fails(&args, 2)
    };
    assert_eq!(
        command(Some("codex")),
        "error: claude: ninguna integración utilizable desde el orquestador codex\n"
    );
    assert_eq!(
        command(None),
        "error: claude: ninguna integración utilizable sin orquestador indicado\n"
    );
}

#[test]
fn comprobar_no_sondea_proveedores_deshabilitados() {
    let orq = Orq::installed();
    orq.change_provider("kimi", |kimi| kimi["habilitado"] = json!(false));
    let check = orq.json(&["comprobar"]);
    assert_eq!(
        check["kimi"],
        json!({"habilitado": false, "estado_verificacion": "verificado"})
    );
    assert_eq!(check["codex"]["codex-cli"]["ok"], true);
}

#[test]
fn sin_ejecutables_las_consultas_lo_dicen() {
    let orq = Orq::new();
    assert_eq!(
        orq.fails(&["modelos", "--proveedor", "codex"], 2),
        "error: no se encuentra 'codex' en PATH\n"
    );
    assert_eq!(
        orq.fails(&["cuota", "--proveedor", "kimi"], 2),
        "error: no se encuentra 'kimi' en PATH\n"
    );
    let missing = |executable: &str| format!("no se encuentra '{executable}' en PATH");
    let probe = |executable: &str| json!({"ok": false, "detalle": missing(executable)});
    assert_eq!(
        orq.json(&["comprobar", "--catalogo"]),
        json!({
            "claude": {
                "claude-agent": {"ok": null, "detalle": "comprobar en la sesión: esquema real de la herramienta Agent"},
                "claude-cli": probe("claude")
            },
            "codex": {"codex-cli": probe("codex"), "catalogo": format!("error: {}", missing("codex"))},
            "kimi": {"kimi-cli": probe("kimi"), "catalogo": format!("error: {}", missing("kimi"))},
            "antigravity": {"antigravity-cli": probe("agy"), "catalogo": format!("error: {}", missing("agy"))}
        })
    );
}

#[test]
fn registrar_tarea_de_ejecucion_inexistente_falla_sin_escribir() {
    let orq = Orq::new();
    let task = json!({"ejecucion_id": "NO", "id": "T1", "rol": "implementacion",
                      "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"});
    let stderr = orq.fails(&["registrar", "tarea", "--datos", &task.to_string()], 1);
    assert_eq!(
        stderr,
        "error: error del histórico SQLite: FOREIGN KEY constraint failed\n"
    );
    let tasks: i64 = rusqlite::Connection::open(orq.path("d").join("h.sqlite3"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM tareas", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tasks, 0);
}

#[test]
fn capacidad_exige_orquestador_proveedor_modelo() {
    let orq = Orq::new();
    let capacity = orq.capacity();
    assert_eq!(
        orq.fails(
            &[
                "capacidad",
                "--orquestador",
                "claude",
                "--capacidad",
                &capacity
            ],
            1
        ),
        "error: --orquestador debe tener la forma proveedor/modelo\n"
    );
    assert!(!orq.path("capacidad.json").exists());
}

#[test]
fn validar_plan_rechaza_json_no_valido() {
    let orq = Orq::new();
    let result = output(orq.command(&["validar-plan", "-"]), Some("{broken"));
    assert_eq!(result.status.code(), Some(1));
    let stderr = text(&result.stderr);
    assert!(stderr.starts_with("error: JSON no válido"), "{stderr}");
}

#[test]
fn registrar_rechaza_datos_que_no_son_un_objeto() {
    let orq = Orq::new();
    for kind in [
        "ejecucion",
        "fin-ejecucion",
        "tarea",
        "asignacion",
        "cierre",
        "evaluacion",
    ] {
        let result = output(
            orq.command(&["registrar", kind, "--datos", "-"]),
            Some("[]"),
        );
        assert_eq!(result.status.code(), Some(1), "{kind}");
        assert_eq!(
            text(&result.stderr),
            "error: --datos debe ser un objeto JSON\n",
            "{kind}"
        );
    }
    assert!(!orq.path("d").join("h.sqlite3").exists());
}

#[test]
fn lanzar_rechaza_la_integracion_nativa() {
    let orq = Orq::installed();
    let brief = orq.write("b.md", "encargo");
    let meta = orq.path("m.json");
    let stderr = orq.fails(
        &[
            "lanzar",
            "--proveedor",
            "claude",
            "--modelo",
            "opus",
            "--rol",
            "implementacion",
            "--orquestador",
            "claude",
            "--repo",
            &orq.text_path("d"),
            "--brief",
            &brief,
            "--meta",
            &meta.display().to_string(),
        ],
        1,
    );
    assert_eq!(
        stderr,
        "integración nativa: lánzala con la herramienta del orquestador usando 'comando'\n"
    );
    assert!(!meta.exists());
}

#[test]
fn comando_no_modifica_el_historico() {
    let orq = Orq::installed();
    orq.record(
        "ejecucion",
        json!({"id": "E1", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}),
    );
    let history = orq.path("d").join("h.sqlite3");
    let before = fs::read(&history).unwrap();
    orq.json(&[
        "comando",
        "--proveedor",
        "codex",
        "--modelo",
        "gpt-6.1-sol",
        "--rol",
        "implementacion",
        "--repo",
        &orq.text_path("d"),
    ]);
    assert_eq!(fs::read(&history).unwrap(), before);
    for sidecar in ["h.sqlite3-wal", "h.sqlite3-shm"] {
        assert!(!orq.path("d").join(sidecar).exists(), "{sidecar}");
    }
}

#[test]
fn quota_warning_prints_a_structured_scope_as_compact_json() {
    let orq = Orq::installed();
    let report = json!({"type": "assistant", "usage_report": {
        "session": {"total_cost_usd": 0},
        "rate_limits": {"limits": [
            {"kind": "session", "group": "session", "percent": 19, "resets_at": null,
             "scope": null, "severity": "normal", "is_active": true},
            {"kind": "weekly_scoped", "group": "weekly", "percent": 8, "resets_at": null,
             "scope": {"model": {"display_name": "Fable"}, "surface": null},
             "severity": "normal", "is_active": false}]}}});
    orq.respond("claude-usage.jsonl", &format!("{report}\n"));
    let quota = orq.json(&["cuota", "--proveedor", "claude"]);
    assert_eq!(
        quota["avisos"],
        json!([
            r#"claude: medidor weekly_scoped (scope/limit {"model":{"display_name":"Fable"},"surface":null}) sin presupuesto en proveedores.json: 92 % restante"#
        ])
    );
}

#[test]
fn cuota_y_catalogo_de_kimi_leen_la_api_local_de_su_servidor_web() {
    let orq = Orq::installed();
    orq.respond(
        "kimi_api_v1_oauth_usage.json",
        r#"{"code":0,"msg":"ok","data":{"kind":"ok","quota":{"usages":{"limit5h":{"usedRatio":0.2675,"resetAt":"2026-11-05T20:57:19Z"},"monthTotal":{"usedRatio":0.2864,"resetAt":"2026-12-04T00:00:00Z"}},"extraUsage":null}}}"#,
    );
    orq.respond(
        "kimi_api_v1_models.json",
        r#"{"code":0,"data":{"items":[{"model":"kimi-code/k3.1-pro","display_name":"K3.1 Pro","support_efforts":["low","high"],"default_effort":"high"}]}}"#,
    );
    let quota = orq.json(&["cuota", "--proveedor", "kimi"]);
    let budget = &quota["presupuestos"]["kimi-suscripcion"];
    assert_eq!(budget["restante_pct"], 71.4, "{quota}");
    assert_eq!(budget["fuente"], "kimi-usages");
    let windows: Vec<&Value> = budget["ventanas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|window| &window["id"])
        .collect();
    assert_eq!(windows, ["limit5h", "monthTotal"]);
    assert_eq!(quota["avisos"], json!([]));
    assert_eq!(
        orq.json(&["modelos", "--proveedor", "kimi"]),
        json!([{"id": "kimi-code/k3.1-pro", "nombre": "K3.1 Pro", "esfuerzos": ["low", "high"],
                "esfuerzo_predeterminado": "high"}])
    );
}

#[cfg(windows)]
#[test]
fn comprobar_y_comando_usan_el_ejecutable_nativo_tras_el_shim_npm() {
    let orq = Orq::installed();
    let bin = orq.path("bin");
    fs::remove_file(bin.join("claude.exe")).unwrap();
    fs::write(bin.join("claude.cmd"), "@echo shim-fixture\r\n").unwrap();
    let delegate = bin.join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
    fs::create_dir_all(delegate.parent().unwrap()).unwrap();
    fs::copy(fake_cli(), &delegate).unwrap();
    let check = orq.json(&["comprobar"]);
    assert_eq!(
        check["claude"]["claude-cli"],
        json!({"ok": true, "version": "claude 9.9.9 (falso)", "detalle": null})
    );
    let extra = orq.path("a&b");
    fs::create_dir_all(&extra).unwrap();
    let extra = extra.display().to_string();
    let command = orq.json(&[
        "comando",
        "--proveedor",
        "claude",
        "--modelo",
        "opus",
        "--rol",
        "implementacion",
        "--orquestador",
        "codex",
        "--repo",
        &orq.text_path("d"),
        "--add-dir",
        &extra,
    ]);
    assert_eq!(
        command["argv"][0],
        bin.join("claude.cmd").display().to_string()
    );
    assert_eq!(add_dirs(&command), [extra.as_str()]);
    let meta = orq.path("m.json");
    let stderr = orq.fails(
        &[
            "lanzar",
            "--proveedor",
            "claude",
            "--modelo",
            "opus",
            "--rol",
            "implementacion",
            "--orquestador",
            "codex",
            "--repo",
            &orq.text_path("d"),
            "--add-dir",
            &extra,
            "--brief",
            &orq.write("b.md", "encargo"),
            "--meta",
            &meta.display().to_string(),
        ],
        2,
    );
    assert_eq!(
        stderr,
        format!("error: argumento con metacaracteres de cmd.exe no permitido: {extra:?}\n")
    );
    assert!(!meta.exists());
}

#[test]
fn configuracion_parcial_nombra_el_archivo_que_falta() {
    for (present, missing) in [
        ("proveedores.json", "politica.json"),
        ("politica.json", "proveedores.json"),
    ] {
        let orq = Orq::installed();
        fs::remove_file(orq.root().join(missing)).unwrap();
        let mut command = orq.bare();
        command.arg("validar");
        let result = output(command, None);
        assert_eq!(result.status.code(), Some(1), "{present}");
        assert_eq!(
            text(&result.stderr),
            format!(
                "error: falta {missing} en {}; restáuralo o cópialo de otra instalación\n",
                orq.root().display()
            )
        );
        assert!(orq.root().join(present).exists());
    }
}

#[test]
fn registrar_tarea_con_secreto_en_la_descripcion_falla_sin_escribir() {
    let orq = Orq::new();
    orq.record(
        "ejecucion",
        json!({"id": "E1", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}),
    );
    let secret = format!("sk-{}", "a1".repeat(10));
    let task = json!({"ejecucion_id": "E1", "id": "T1", "rol": "implementacion",
                      "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media",
                      "descripcion": format!("clave {secret}")});
    let result = orq.run(&["registrar", "tarea", "--datos", &task.to_string()]);
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(
        text(&result.stderr),
        "error: descripcion: parece contener un secreto; no se registra\n"
    );
    assert!(!text(&result.stdout).contains(&secret));
    let tasks: i64 = rusqlite::Connection::open(orq.path("d").join("h.sqlite3"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM tareas", [], |row| row.get(0))
        .unwrap();
    assert_eq!(tasks, 0);
}

#[test]
fn los_diagnosticos_de_stderr_redactan_secretos() {
    let orq = Orq::installed();
    let secret = "sk-ABCDEFGHIJKLMNOPQRST";
    assert_eq!(
        orq.fails(&["proveedor", "activar", secret], 2),
        "error: proveedor desconocido: [redactado]\n"
    );
    let usage = orq.fails(&["registrar", secret], 2);
    assert!(
        usage.starts_with("error: valor no válido '[redactado]' para "),
        "{usage}"
    );
    assert!(!usage.contains(secret));
}

#[test]
fn el_falso_servidor_kimi_solo_sirve_sus_dos_endpoints() {
    let orq = Orq::installed();
    orq.respond("kimi_api_v1_otro.json", "{}");
    orq.respond("kimi_api_v1_models.json", "{}");
    let kimi = orq
        .path("bin")
        .join(format!("kimi{}", env::consts::EXE_SUFFIX));
    let status = |path: &str| {
        let mut server = support::ChildGuard::new(
            Command::new(&kimi)
                .args(["web", "--port", "0"])
                .env(RESPONSES_ENV, orq.path("respuestas"))
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut announced = BufReader::new(server.as_mut().stdout.as_mut().unwrap()).lines();
        let port: u16 = announced
            .next()
            .unwrap()
            .unwrap()
            .strip_prefix("Puerto: ")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(announced.next().unwrap().unwrap(), "Token: prueba");
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer prueba\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        server.into_inner().wait().unwrap();
        response.lines().next().unwrap_or_default().to_owned()
    };
    assert_eq!(status("/api/v1/models"), "HTTP/1.1 200 OK");
    assert_eq!(status("/api/v1/otro"), "HTTP/1.1 404 Not Found");
}
