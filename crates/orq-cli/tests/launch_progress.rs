use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use serde_json::Value;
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
    let transcript = fs::read(dir.join(format!("{name}.jsonl"))).unwrap();
    io::stdout().write_all(&transcript).unwrap();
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

    fn launch(&self, provider: &Provider, extra: &[&str], stdin: impl AsRef<[u8]>) -> Output {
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
        let path = |name: &str| self.path(name).display().to_string();
        command
            .env("PATH", self.path("bin"))
            .env("ORQ_DATA_DIR", self.path("datos"))
            .env("ORQ_P5_FALSO", self.path("falso"))
            .args([
                "lanzar".into(),
                "--sin-sandbox-autorizado".into(),
                format!("--orquestador={}", provider.orchestrator),
                format!("--proveedor={}", provider.id),
                format!("--modelo={}", provider.model),
                "--rol=implementacion".into(),
                format!("--repo={}", path("repo")),
                format!("--meta={}", path(&format!("{}.meta.json", provider.id))),
                format!("--salida={}", path(&format!("{}.md", provider.id))),
            ])
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_ref())
            .unwrap();
        child.wait_with_output().unwrap()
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
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("orq-launch-progress-fake");
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("fake.rs");
        fs::write(&source, FAKE_SOURCE).unwrap();
        let executable = dir.join(format!("fake{}", env::consts::EXE_SUFFIX));
        let status = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition", "2024", "-o"])
            .arg(&executable)
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        executable
    })
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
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
