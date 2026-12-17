mod support;

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{ChildGuard, text};
use tempfile::TempDir;

const FAKE_SOURCE: &str = r#"
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;

fn main() {
    let name = env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().to_lowercase();
    let mut brief = String::new();
    io::stdin().read_to_string(&mut brief).unwrap();
    let dir = PathBuf::from(env::var_os("ORQ_P5_FALSO").unwrap());
    fs::write(dir.join(format!("{name}.brief")), &brief).unwrap();
    if let Ok(report) = fs::read_to_string(dir.join(format!("{name}.informe"))) {
        let (path, body) = report.split_once('\n').unwrap();
        fs::write(path, body).unwrap();
    }
    if let Ok(stderr) = fs::read(dir.join(format!("{name}.stderr"))) {
        io::stderr().write_all(&stderr).unwrap();
    }
    if let Ok(wait_path) = fs::read_to_string(dir.join(format!("{name}.esperar"))) {
        let sentinel = PathBuf::from(wait_path.trim());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !sentinel.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    let transcript = fs::read(dir.join(format!("{name}.jsonl"))).unwrap();
    io::stdout().write_all(&transcript).unwrap();
    if let Ok(code) = fs::read_to_string(dir.join(format!("{name}.codigo"))) {
        std::process::exit(code.trim().parse::<i32>().unwrap());
    }
}
"#;

struct Provider {
    id: &'static str,
    executable: &'static str,
    model: &'static str,
    orchestrator: &'static str,
    transcript: &'static str,
    lines: [&'static str; 2],
}

const PROVIDERS: [Provider; 4] = [
    Provider {
        id: "codex",
        executable: "codex",
        model: "gpt-6.2-sol",
        orchestrator: "claude",
        transcript: "codex/fixtures/exec.stream.jsonl",
        lines: [
            "herramienta: command_execution: cat src/main.rs",
            "asistente: Lectura terminada.",
        ],
    },
    Provider {
        id: "antigravity",
        executable: "agy",
        model: "gemini-4-neon",
        orchestrator: "claude",
        transcript: "antigravity/fixtures/stdout.stream.jsonl",
        lines: [
            "herramienta: run_command: echo hola",
            "asistente: Hola, listo.",
        ],
    },
    Provider {
        id: "kimi",
        executable: "kimi",
        model: "kimi-code/k3.1-pro",
        orchestrator: "claude",
        transcript: "kimi/fixtures/stdout.stream.jsonl",
        lines: [
            "herramienta: Read: src/main.rs",
            "asistente: Lectura terminada.",
        ],
    },
    Provider {
        id: "claude",
        executable: "claude",
        model: "claude-sonnet-5-5",
        orchestrator: "codex",
        transcript: "claude/fixtures/worker.stream.jsonl",
        lines: [
            r"herramienta: Read: C:\proyectos\demo\src\main.rs",
            "asistente: El ejemplo contiene una función main.",
        ],
    },
];

struct Orq {
    dir: TempDir,
}

impl Orq {
    fn new() -> Self {
        let orq = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        for name in ["bin", "datos", "homes", "falso", "repo"] {
            fs::create_dir_all(orq.path(name)).unwrap();
        }
        let defaults = engine().join("defaults");
        for name in ["proveedores.json", "politica.json"] {
            fs::copy(defaults.join(name), orq.path("datos").join(name)).unwrap();
        }
        for provider in &PROVIDERS {
            let bin = orq.path("bin").join(format!(
                "{}{}",
                provider.executable,
                env::consts::EXE_SUFFIX
            ));
            fs::copy(fake(), bin).unwrap();
            fs::copy(
                engine().join("src/providers").join(provider.transcript),
                orq.path("falso")
                    .join(format!("{}.jsonl", provider.executable)),
            )
            .unwrap();
        }
        orq
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn brief(&self, name: &str, text: &str) -> String {
        let path = self.path(name);
        fs::write(&path, text).unwrap();
        path.display().to_string()
    }

    fn command(&self) -> Command {
        let mut command = support::clean_orq_command();
        for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "KIMI_CODE_HOME"] {
            command.env(key, self.path("homes"));
        }
        command
            .env("PATH", self.path("bin"))
            .env("ORQ_DATA_DIR", self.path("datos"))
            .env("ORQ_P5_FALSO", self.path("falso"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn json(&self, args: &[&str]) -> Value {
        let output = self.command().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn assignment(&self, provider: &Provider, integration: &str) -> String {
        let record =
            |kind: &str, data: Value| self.json(&["registrar", kind, "--datos", &data.to_string()]);
        record(
            "ejecucion",
            json!({"id": "E1", "orquestador_proveedor": "claude", "orquestador_modelo": "claude-opus-5-5"}),
        );
        record(
            "tarea",
            json!({"ejecucion_id": "E1", "id": provider.id, "rol": "implementacion",
                   "categorias": ["implementacion"], "complejidad": 2, "criticidad": "media"}),
        );
        record(
            "asignacion",
            json!({"ejecucion_id": "E1", "tarea_id": provider.id, "proveedor": provider.id,
                   "modelo": provider.model, "adaptador": integration}),
        )["asignacion_id"]
            .to_string()
    }

    fn closed(&self, assignment: &str) -> (String, Option<String>, Option<Value>) {
        rusqlite::Connection::open(self.path("datos").join("historico.sqlite3"))
            .unwrap()
            .query_row(
                "SELECT estado, causa_fallo, metricas FROM asignaciones WHERE id=?",
                [assignment.parse::<i64>().unwrap()],
                |row| {
                    let metrics: Option<String> = row.get(2)?;
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        metrics.map(|text| serde_json::from_str(&text).unwrap()),
                    ))
                },
            )
            .unwrap()
    }

    fn fake(&self, provider: &Provider, extension: &str, body: &str) {
        fs::write(
            self.path("falso")
                .join(format!("{}.{extension}", provider.executable)),
            body,
        )
        .unwrap();
    }

    fn report(&self, provider: &Provider) -> PathBuf {
        self.path(&format!("{}.md", provider.id))
    }

    fn launch(&self, provider: &Provider, extra: &[&str], stdin: impl AsRef<[u8]>) -> Output {
        let mut child = self.launch_command(provider, extra).spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_ref())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn launch_command(&self, provider: &Provider, extra: &[&str]) -> Command {
        let path = |name: &str| self.path(name).display().to_string();
        let mut command = self.command();
        command
            .args([
                "lanzar".into(),
                "--sin-sandbox-autorizado".into(),
                format!("--orquestador={}", provider.orchestrator),
                format!("--proveedor={}", provider.id),
                format!("--modelo={}", provider.model),
                "--rol=implementacion".into(),
                format!("--repo={}", path("repo")),
                format!("--meta={}", path(&format!("{}.meta.json", provider.id))),
                format!("--salida={}", self.report(provider).display()),
            ])
            .args(extra);
        command
    }

    fn received_brief(&self, provider: &Provider) -> String {
        let name = format!("{}.brief", provider.executable);
        fs::read_to_string(self.path("falso").join(name)).unwrap()
    }
}

fn engine() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../orq-engine")
}

fn fake() -> &'static Path {
    static FAKE: OnceLock<PathBuf> = OnceLock::new();
    FAKE.get_or_init(|| {
        support::compile_fake_source("orq-launch-progress-fake", "fake", FAKE_SOURCE)
    })
}

fn meta(output: &Output) -> Value {
    let meta: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(meta["estado"].is_string(), "{meta}");
    meta
}

#[test]
fn progreso_writes_one_stderr_line_per_message_and_tool_call() {
    let orq = Orq::new();
    let common = orq.brief("comun.md", "Bloque común");
    for provider in &PROVIDERS {
        let output = orq.launch(
            provider,
            &[&format!("--brief={common}"), "--brief=-", "--progreso"],
            "Pista desde stdin",
        );
        meta(&output);
        let stderr = text(&output.stderr);
        assert_eq!(
            stderr.lines().collect::<Vec<_>>(),
            provider.lines,
            "{}",
            provider.id
        );
    }
}

#[test]
fn progreso_prints_the_final_json_record_without_a_line_feed() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    fs::write(
        orq.path("falso/codex.jsonl"),
        r#"{"type":"item.completed","item":{"id":"final","type":"agent_message","text":"Último mensaje."}}"#,
    )
    .unwrap();

    let output = orq.launch(codex, &["--brief=-", "--progreso"], "Pista");

    assert_eq!(meta(&output)["estado"], "terminado");
    assert_eq!(text(&output.stderr), "asistente: Último mensaje.\n");
}

#[test]
fn progreso_collapses_c0_c1_and_bidi_controls() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let transcript = serde_json::json!({
        "type": "item.completed",
        "item": {
            "id": "final",
            "type": "agent_message",
            "text": "uno\r\n\x1bdos\u{007f}\u{0080}\u{009f}tres\u{200e}\u{200f}cuatro\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}cinco\u{2066}\u{2067}\u{2068}\u{2069}seis"
        }
    });
    fs::write(orq.path("falso/codex.jsonl"), format!("{transcript}\n")).unwrap();

    let output = orq.launch(codex, &["--brief=-", "--progreso"], "Pista");

    assert_eq!(meta(&output)["estado"], "terminado");
    assert_eq!(
        text(&output.stderr),
        "asistente: uno dos tres cuatro cinco seis\n"
    );
}

#[test]
fn without_progreso_stderr_has_no_progress_lines() {
    let orq = Orq::new();
    let common = orq.brief("comun.md", "Bloque común");
    for provider in &PROVIDERS {
        let output = orq.launch(provider, &["--brief", &common], "");
        meta(&output);
        assert_eq!(text(&output.stderr), "", "{}", provider.id);
    }
}

#[test]
fn brief_from_stdin_keeps_its_position_between_files() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let first = orq.brief("uno.md", "Bloque común");
    let last = orq.brief("tres.md", "Cierre");
    let output = orq.launch(
        codex,
        &["--brief", &first, "--brief", "-", "--brief", &last],
        "Pista ñandú — 漢字\r\n",
    );
    assert_eq!(meta(&output)["estado"], "terminado");
    assert_eq!(
        orq.received_brief(codex),
        "Bloque común\n\nPista ñandú — 漢字\n\n\nCierre"
    );
}

#[test]
fn a_second_stdin_brief_is_rejected_before_launching() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let output = orq.launch(codex, &["--brief=-", "--brief", "-"], "Pista");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"");
    assert_eq!(
        text(&output.stderr).trim_end(),
        "error: --brief - solo puede aparecer una vez"
    );
    assert!(!orq.path("codex.meta.json").exists());
}

#[test]
fn stdin_brief_read_failure_does_not_acquire_the_data_lock() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];

    let output = orq.launch(codex, &["--brief=-"], [0xff]);

    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).starts_with("error: no se pudo leer --brief -:"));
    assert!(!orq.path("datos/data.lock").exists());
    assert!(!orq.path("codex.meta.json").exists());
}

const AGY_429: &str = "RESOURCE_EXHAUSTED (code 429): Individual quota reached. Resets in 1h1m3s.";
const PARTIAL: &str = "⏳ Checking scroll dimensions…";
const AGY_DENIED_STREAM: &str =
    include_str!("../../orq-engine/src/providers/antigravity/fixtures/denied.stream.jsonl");
const AGY_DENIED_PATH: &str = r"C:\fixture\skills\always\SKILL.md";
const AGY_JETSKI_DENIAL: &str = r#"jetski: no output produced — a tool required the "read_file" permission that headless mode cannot prompt for, so it was auto-denied. Add an allow-rule for the fixture."#;

#[test]
fn antigravity_read_only_denial_explains_the_missing_report() {
    let orq = Orq::new();
    let agy = &PROVIDERS[1];
    orq.fake(agy, "jsonl", AGY_DENIED_STREAM);
    orq.fake(agy, "stderr", &format!("{AGY_JETSKI_DENIAL}\n"));

    let output = orq.launch(agy, &["--brief=-", "--solo-lectura"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["codigo_salida"], 0);
    assert_eq!(meta["causa_fallo"], "permisos");
    assert_eq!(meta["salida_existe"], false);
    assert_eq!(
        meta["detalle_error"],
        format!("permiso denegado en modo headless: read_file ({AGY_DENIED_PATH})")
    );
    assert!(meta["argv"].as_array().unwrap().iter().any(|arg| {
        arg.as_str()
            .is_some_and(|arg| arg.ends_with("agy-revisor.json"))
    }));
    let saved: Value =
        serde_json::from_slice(&fs::read(orq.path("antigravity.meta.json")).unwrap()).unwrap();
    assert_eq!(saved, meta);
}

#[test]
fn antigravity_can_explain_a_denial_from_stderr_alone() {
    let orq = Orq::new();
    let agy = &PROVIDERS[1];
    orq.fake(agy, "jsonl", "");
    orq.fake(
        agy,
        "stderr",
        &format!("{AGY_JETSKI_DENIAL}\njetski: logging finished\n"),
    );

    let output = orq.launch(agy, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["codigo_salida"], 0);
    assert_eq!(meta["causa_fallo"], "permisos");
    assert_eq!(meta["detalle_error"], AGY_JETSKI_DENIAL);
}

#[test]
fn antigravity_permission_detail_is_redacted_and_uses_the_existing_character_cut() {
    let orq = Orq::new();
    let agy = &PROVIDERS[1];
    let secret = "sk-ABCDEFGHIJKLMNOP";
    let long_path = format!(
        "C:\\fixture\\429 {secret}\t \u{0085}\u{202e}{}",
        "漢".repeat(300)
    );
    let escaped_path = serde_json::to_string(&long_path).unwrap();
    orq.fake(
        agy,
        "jsonl",
        &AGY_DENIED_STREAM.replace(
            &serde_json::to_string(AGY_DENIED_PATH).unwrap(),
            &escaped_path,
        ),
    );

    let output = orq.launch(agy, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["causa_fallo"], "permisos");
    let detail = meta["detalle_error"].as_str().unwrap();
    let prefix = r"permiso denegado en modo headless: read_file (C:\fixture\429 [redactado] ";
    let expected = format!("{prefix}{}…", "漢".repeat(300 - prefix.chars().count()));
    assert_eq!(detail, expected);
    assert!(!text(&output.stdout).contains(secret));
}

fn seconds_between(later: &Value, earlier: &Value) -> i64 {
    rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row(
            "SELECT CAST(strftime('%s', ?1) AS INTEGER) - CAST(strftime('%s', ?2) AS INTEGER)",
            [later.as_str().unwrap(), earlier.as_str().unwrap()],
            |row| row.get(0),
        )
        .unwrap()
}

fn antigravity_quota(orq: &Orq) -> &'static Provider {
    let agy = &PROVIDERS[1];
    orq.fake(
        agy,
        "jsonl",
        &format!(
            "{}\n{}\n",
            json!({"event": "init", "conversation_id": "conv-429", "init": {"model": "gemini-4-neon"}}),
            json!({"event": "result", "result": {"conversation_id": "conv-429", "status": "ERROR", "response": PARTIAL, "num_turns": 1}})
        ),
    );
    orq.fake(
        agy,
        "stderr",
        &format!(
            "AGY_ERROR: {}\n",
            json!({"short_error": AGY_429, "status": "RESOURCE_EXHAUSTED", "error_code": 429, "retryable": true})
        ),
    );
    agy
}

#[test]
fn antigravity_quota_after_the_report_completes_with_a_warning() {
    let orq = Orq::new();
    let agy = antigravity_quota(&orq);
    let report = "# TA\n\nInforme completo.\n";
    orq.fake(
        agy,
        "informe",
        &format!("{}\n{report}", orq.report(agy).display()),
    );
    let assignment = orq.assignment(agy, "antigravity-cli");

    let output = orq.launch(agy, &["--brief=-", "--asignacion", &assignment], "Pista");

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "terminado");
    assert_eq!(meta["aviso"], "cuota");
    assert_eq!(meta["detalle_error"], AGY_429);
    assert_eq!(seconds_between(&meta["reset_cuota"], &meta["fin"]), 3663);
    assert!(meta["reset_cuota"].as_str().unwrap().ends_with("+00:00"));
    assert!(meta.get("causa_fallo").is_none());
    assert!(meta.get("salida_origen").is_none());
    assert_eq!(fs::read_to_string(orq.report(agy)).unwrap(), report);
    assert_eq!(
        orq.closed(&assignment),
        (
            "terminado".into(),
            None,
            Some(json!({"aviso": "cuota", "reset_cuota": meta["reset_cuota"]}))
        )
    );
}

#[test]
fn antigravity_quota_without_a_report_fails_with_the_cause() {
    let orq = Orq::new();
    let agy = antigravity_quota(&orq);
    let assignment = orq.assignment(agy, "antigravity-cli");

    let output = orq.launch(agy, &["--brief=-", "--asignacion", &assignment], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert_eq!(meta["salida_origen"], "último mensaje del trabajador");
    assert_eq!(seconds_between(&meta["reset_cuota"], &meta["fin"]), 3663);
    assert!(meta.get("aviso").is_none());
    assert!(
        fs::read_to_string(orq.report(agy))
            .unwrap()
            .starts_with(PARTIAL)
    );
    let (state, cause, metrics) = orq.closed(&assignment);
    assert_eq!(
        (state.as_str(), cause.as_deref()),
        ("fallido", Some("cuota"))
    );
    assert_eq!(metrics, Some(json!({"reset_cuota": meta["reset_cuota"]})));
}

#[test]
fn codex_usage_limit_is_a_quota_failure_and_never_gets_the_report_path() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let limit = "You've hit your usage limit. Upgrade to Pro or try again at 10:35 PM.";
    orq.fake(
        codex,
        "jsonl",
        &format!(
            "{}\n{}\n",
            json!({"type": "turn.started"}),
            json!({"type": "turn.failed", "error": {"message": format!("usage_limit_exceeded: {limit}")}})
        ),
    );

    let output = orq.launch(codex, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let failed = meta(&output);
    assert_eq!(failed["estado"], "fallido");
    assert_eq!(failed["causa_fallo"], "cuota");
    assert_eq!(
        failed["detalle_error"],
        format!("usage_limit_exceeded: {limit}")
    );
    assert!(failed.get("reset_cuota").is_none());
    let argv = failed["argv"].as_array().unwrap();
    let report = orq.report(codex).display().to_string();
    assert!(!argv.contains(&json!("-o")));
    assert!(!argv.contains(&json!(report)));

    let written = "# R1\n\nInforme del trabajador.\n";
    orq.fake(codex, "informe", &format!("{report}\n{written}"));
    orq.fake(
        codex,
        "jsonl",
        &format!(
            "{}\n",
            json!({"type": "item.completed", "item": {"id": "final", "type": "agent_message", "text": "Resumen final."}})
        ),
    );

    let completed = meta(&orq.launch(codex, &["--brief=-"], "Pista"));

    assert_eq!(completed["estado"], "terminado");
    assert!(completed.get("salida_origen").is_none());
    assert_eq!(fs::read_to_string(orq.report(codex)).unwrap(), written);
}

#[test]
fn kimi_quota_on_stderr_is_a_quota_failure() {
    let orq = Orq::new();
    let kimi = &PROVIDERS[2];
    orq.fake(
        kimi,
        "stderr",
        "Error: 429 Too Many Requests: usage limit reached\n",
    );
    orq.fake(kimi, "codigo", "1");

    let output = orq.launch(kimi, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert_eq!(
        meta["detalle_error"],
        "Error: 429 Too Many Requests: usage limit reached"
    );
}

#[test]
fn kimi_success_with_429_on_stderr_is_not_a_quota_failure() {
    let orq = Orq::new();
    let kimi = &PROVIDERS[2];
    orq.fake(
        kimi,
        "stderr",
        "src/rate_limit.rs:429 ok, 429 tests passed\n",
    );

    let output = orq.launch(kimi, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "terminado");
    for key in ["causa_fallo", "aviso", "detalle_error", "reset_cuota"] {
        assert!(meta.get(key).is_none(), "{key}");
    }
}

#[test]
fn antigravity_recovered_429_is_not_a_quota_warning() {
    let orq = Orq::new();
    let agy = antigravity_quota(&orq);
    orq.fake(
        agy,
        "jsonl",
        &format!(
            "{}\n",
            json!({"event": "result", "result": {"conversation_id": "conv-429", "status": "SUCCESS", "response": "Hecho.", "num_turns": 2}})
        ),
    );

    let output = orq.launch(agy, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "terminado");
    for key in ["causa_fallo", "aviso", "detalle_error", "reset_cuota"] {
        assert!(meta.get(key).is_none(), "{key}");
    }
}

#[test]
fn an_empty_report_before_a_quota_failure_is_not_a_delivery() {
    let orq = Orq::new();
    let agy = antigravity_quota(&orq);
    orq.fake(agy, "informe", &format!("{}\n", orq.report(agy).display()));

    let output = orq.launch(agy, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert!(meta.get("aviso").is_none());
}

#[test]
fn a_rejected_launch_creates_no_folders() {
    let orq = Orq::new();
    let kimi = &PROVIDERS[2];
    let nested = orq.path("nuevo");
    let launch = |brief: &str| {
        let mut command = orq.command();
        command.args([
            "lanzar".into(),
            "--sin-sandbox-autorizado".into(),
            format!("--orquestador={}", kimi.orchestrator),
            format!("--proveedor={}", kimi.id),
            format!("--modelo={}", kimi.model),
            "--rol=implementacion".into(),
            format!("--repo={}", orq.path("repo").display()),
            format!("--meta={}", nested.join("meta").join("kimi.json").display()),
            format!(
                "--salida={}",
                nested.join("salida").join("kimi.md").display()
            ),
            format!("--scratch={}", nested.join("scratch").display()),
            format!("--brief={brief}"),
        ]);
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"Pista").unwrap();
        child.wait_with_output().unwrap()
    };

    let rejected = launch(&orq.path("no-existe.md").display().to_string());

    assert_ne!(rejected.status.code(), Some(0));
    assert!(!nested.exists(), "{}", text(&rejected.stderr));

    let accepted = launch("-");

    assert_eq!(
        accepted.status.code(),
        Some(0),
        "{}",
        text(&accepted.stderr)
    );
    assert!(nested.join("meta").join("kimi.brief.md").is_file());
    assert!(nested.join("scratch").is_dir());
}

#[test]
fn an_untouched_report_from_before_the_launch_is_not_a_delivery() {
    let orq = Orq::new();
    let agy = antigravity_quota(&orq);
    let previous = "# Intento anterior\n";
    fs::write(orq.report(agy), previous).unwrap();

    let output = orq.launch(agy, &["--brief=-"], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert!(meta.get("aviso").is_none());
    assert_eq!(fs::read_to_string(orq.report(agy)).unwrap(), previous);
}

#[test]
fn codex_launch_persists_tokens_in_meta_and_history() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    orq.fake(
        codex,
        "jsonl",
        &format!(
            "{}\n{}\n{}\n",
            json!({"type": "thread.started", "thread_id": "33333333-3333-4333-8333-333333333333"}),
            json!({"type": "item.completed", "item": {"id": "final", "type": "agent_message", "text": "Informe listo."}}),
            json!({"type": "turn.completed", "usage": {"input_tokens": 1018741, "cached_input_tokens": 919854, "cache_write_input_tokens": 0, "output_tokens": 6260, "reasoning_output_tokens": 2025}})
        ),
    );
    let assignment = orq.assignment(codex, "codex-cli");

    let output = orq.launch(codex, &["--brief=-", "--asignacion", &assignment], "Pista");

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let meta = meta(&output);
    let expected = json!({
        "entrada": 98887,
        "salida": 6260,
        "pensamiento": 2025,
        "cache_leida": 919854,
        "total": 105147
    });
    assert_eq!(meta["metadatos"]["tokens"], expected);
    assert_eq!(
        orq.closed(&assignment),
        ("terminado".into(), None, Some(json!({"tokens": expected})))
    );
}

#[test]
fn progreso_emits_heartbeat_lines_while_silent_worker_runs() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let sentinel = orq.path("continuar");
    orq.fake(codex, "esperar", &sentinel.display().to_string());
    orq.fake(codex, "jsonl", "");
    let path = |name: &str| orq.path(name).display().to_string();
    let spawn = |extra: &[&str]| {
        let mut command = orq.command();
        command
            .env("ORQ_LATIDO_S", "1")
            .args([
                "lanzar".into(),
                "--sin-sandbox-autorizado".into(),
                format!("--orquestador={}", codex.orchestrator),
                format!("--proveedor={}", codex.id),
                format!("--modelo={}", codex.model),
                "--rol=implementacion".into(),
                format!("--repo={}", path("repo")),
                format!("--meta={}", path("latido.meta.json")),
                format!("--salida={}", orq.report(codex).display()),
                "--brief=-".into(),
            ])
            .args(extra);
        let mut child = ChildGuard::new(command.spawn().unwrap());
        child
            .as_mut()
            .stdin
            .take()
            .unwrap()
            .write_all(b"Pista")
            .unwrap();
        child
    };

    let mut child = spawn(&["--progreso"]);
    let stderr = BufReader::new(child.as_mut().stderr.take().unwrap());
    let (sender, receiver) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in stderr.lines() {
            if sender.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    let mut lines = Vec::new();
    while lines.len() < 2 {
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("heartbeat line before timeout");
        lines.push(line);
    }
    fs::write(&sentinel, "ok").unwrap();
    lines.extend(receiver);
    reader.join().unwrap();

    let with_progress = child.into_inner().wait_with_output().unwrap();
    assert_eq!(with_progress.status.code(), Some(0));
    let meta_with = meta(&with_progress);
    let pid = u32::try_from(meta_with["pid"].as_u64().unwrap()).unwrap();
    assert!(!orq_engine::supervisor::process::pid_is_alive(pid));
    assert!(lines.len() >= 2, "{lines:?}");
    for line in &lines {
        let seconds = line
            .strip_prefix("latido: ")
            .and_then(|rest| rest.strip_suffix(" s"))
            .and_then(|value| value.parse::<u64>().ok());
        assert!(seconds.is_some_and(|value| value >= 1), "{line}");
        for forbidden in ["asistente: ", "herramienta: ", "aviso: ", "error: "] {
            assert!(!line.starts_with(forbidden), "{line}");
        }
    }

    fs::remove_file(&sentinel).unwrap();
    let brief_marker = orq
        .path("falso")
        .join(format!("{}.brief", codex.executable));
    let _ = fs::remove_file(&brief_marker);
    let child = spawn(&[]);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !brief_marker.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_millis(1500));
    fs::write(&sentinel, "ok").unwrap();
    let without_progress = child.into_inner().wait_with_output().unwrap();
    assert_eq!(without_progress.status.code(), Some(0));
    assert_eq!(text(&without_progress.stderr), "");
}

#[test]
fn external_termination_without_classification_sets_infrastructure_cause() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    orq.fake(codex, "jsonl", "");
    orq.fake(codex, "codigo", "-1");
    let assignment = orq.assignment(codex, "codex-cli");

    let output = orq.launch(codex, &["--brief=-", "--asignacion", &assignment], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "infraestructura");
    if cfg!(windows) {
        assert_eq!(meta["codigo_salida"], 4294967295u64);
    }
    assert_eq!(
        orq.closed(&assignment),
        ("fallido".into(), Some("infraestructura".into()), None)
    );
}

#[test]
fn a_relative_repo_is_rejected_before_writing_the_combined_brief() {
    let orq = Orq::new();
    let kimi = &PROVIDERS[2];
    let meta = orq.path("m.json");
    let output = orq
        .command()
        .args([
            "lanzar".into(),
            format!("--proveedor={}", kimi.id),
            format!("--modelo={}", kimi.model),
            "--rol=implementacion".into(),
            "--repo=relativo".into(),
            format!("--brief={}", orq.brief("b.md", "Pista")),
            format!("--meta={}", meta.display()),
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "error: repo debe ser una ruta absoluta\n"
    );
    assert!(!orq.path("m.brief.md").exists());
    assert!(!meta.exists());
}

#[test]
fn structured_provider_error_redacts_secrets_before_compaction_and_cut() {
    let orq = Orq::new();
    let agy = &PROVIDERS[1];
    let secret = "sk-ABCDEFGHIJKLMNOP";
    let error = json!({"relleno": "0".repeat(105), "short_error": AGY_429, "clave": secret});
    orq.fake(
        agy,
        "jsonl",
        &format!(
            "{}\n",
            json!({"event": "result", "result": {"conversation_id": "conv-err", "status": "ERROR", "error": error}})
        ),
    );
    let assignment = orq.assignment(agy, "antigravity-cli");

    let output = orq.launch(agy, &["--brief=-", "--asignacion", &assignment], "Pista");

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert_eq!(seconds_between(&meta["reset_cuota"], &meta["fin"]), 3663);
    let mut redacted = error.clone();
    redacted["clave"] = "[redactado]".into();
    assert_eq!(meta["metadatos"]["error"], redacted);
    assert_eq!(meta["detalle_error"], redacted.to_string());
    let saved = fs::read_to_string(orq.path("antigravity.meta.json")).unwrap();
    for text in [text(&output.stdout), text(&output.stderr), &saved] {
        assert!(!text.contains(secret), "{text}");
    }
    assert_eq!(orq.closed(&assignment).1.as_deref(), Some("cuota"));
}

fn launch_antigravity_error(orq: &Orq, error: &Value) -> (Output, String) {
    let agy = &PROVIDERS[1];
    orq.fake(
        agy,
        "jsonl",
        &format!(
            "{}\n",
            json!({"event": "result", "result": {"conversation_id": "conv-err", "status": "ERROR", "error": error}})
        ),
    );
    let assignment = orq.assignment(agy, "antigravity-cli");
    let output = orq.launch(agy, &["--brief=-", "--asignacion", &assignment], "Pista");
    (output, assignment)
}

#[test]
fn quota_classification_uses_the_provider_error_before_redaction() {
    let orq = Orq::new();
    let secret = "sk-ABCDEFGHIJKLMNOP";
    let error =
        json!({"short_error": format!("clave {secret}-RESOURCE_EXHAUSTED. Resets in 1h1m3s.")});

    let (output, assignment) = launch_antigravity_error(&orq, &error);

    assert_eq!(output.status.code(), Some(1));
    let meta = meta(&output);
    assert_eq!(meta["estado"], "fallido");
    assert_eq!(meta["causa_fallo"], "cuota");
    assert_eq!(seconds_between(&meta["reset_cuota"], &meta["fin"]), 3663);
    let redacted = json!({"short_error": "clave [redactado]. Resets in 1h1m3s."});
    assert_eq!(meta["metadatos"]["error"], redacted);
    assert_eq!(meta["detalle_error"], redacted.to_string());
    assert!(!text(&output.stdout).contains(secret));
    assert_eq!(orq.closed(&assignment).1.as_deref(), Some("cuota"));
}

#[test]
fn structured_provider_error_redacts_object_keys_without_losing_entries() {
    let orq = Orq::new();
    let (first, second) = ("sk-ABCDEFGHIJKLMNOP", "sk-QRSTUVWXYZABCDEF");
    let error = json!({
        "short_error": AGY_429,
        first: "uno",
        second: {first: "dos"},
    });

    let (output, _) = launch_antigravity_error(&orq, &error);

    let meta = meta(&output);
    assert_eq!(meta["causa_fallo"], "cuota");
    let redacted = json!({
        "short_error": AGY_429,
        "[redactado]": "uno",
        "[redactado]#2": {"[redactado]": "dos"},
    });
    assert_eq!(meta["metadatos"]["error"], redacted);
    assert_eq!(meta["detalle_error"], redacted.to_string());
    let saved = fs::read_to_string(orq.path("antigravity.meta.json")).unwrap();
    for text in [text(&output.stdout), &saved] {
        assert!(!text.contains(first) && !text.contains(second), "{text}");
    }
}

#[test]
fn launch_history_warning_is_redacted() {
    let orq = Orq::new();
    let codex = &PROVIDERS[0];
    let assignment = orq.assignment(codex, "codex-cli");
    let secret = "sk-ABCDEFGHIJKLMNOP";
    let data = orq.path(secret);
    fs::create_dir(&data).unwrap();
    for name in ["proveedores.json", "politica.json", "historico.sqlite3"] {
        fs::copy(orq.path("datos").join(name), data.join(name)).unwrap();
    }
    let sentinel = orq.path("continuar");
    orq.fake(codex, "esperar", &sentinel.display().to_string());
    let mut command = orq.launch_command(codex, &["--brief=-", "--asignacion", &assignment]);
    let mut child = ChildGuard::new(command.env("ORQ_DATA_DIR", &data).spawn().unwrap());
    child
        .as_mut()
        .stdin
        .take()
        .unwrap()
        .write_all(b"Pista")
        .unwrap();
    let brief = orq
        .path("falso")
        .join(format!("{}.brief", codex.executable));
    let deadline = Instant::now() + Duration::from_secs(15);
    while !brief.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        thread::sleep(Duration::from_millis(50));
    }
    fs::remove_file(data.join("historico.sqlite3")).unwrap();
    fs::write(&sentinel, "ok").unwrap();

    let output = child.into_inner().wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with("aviso: el histórico ") && stderr.contains("[redactado]"),
        "{stderr}"
    );
    assert!(!stderr.contains(secret), "{stderr}");
}
