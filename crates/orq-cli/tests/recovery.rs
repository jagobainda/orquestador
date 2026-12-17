mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use orq_engine::store::config::{DEFAULT_POLICY, DEFAULT_PROVIDERS};
use orq_engine::store::history::History;
use serde_json::{Value, json};
use tempfile::TempDir;

const PROVIDER: &str = "proveedor";
const MODEL: &str = "modelo";
const PROVIDERS: &str = "proveedores.json";
const POLICY: &str = "politica.json";
const HISTORY: &str = "historico.sqlite3";
const GENERATION: &str = "20261217T100000Z-prueba";

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("datos")
    }

    fn intent(&self) -> PathBuf {
        self.root().join("backups").join("replace.json")
    }

    fn validate(&self) -> Output {
        let mut command = support::clean_orq_command();
        command.env("ORQ_DATA_DIR", self.root()).arg("validar");
        command.output().unwrap()
    }

    fn interrupted_replacement(&self) {
        let generation = self.root().join("backups").join(GENERATION);
        write_config(&generation);
        seed(&generation.join(HISTORY), "primero");
        fs::write(
            generation.join("backup.json"),
            json!({"files": [PROVIDERS, POLICY, HISTORY]}).to_string(),
        )
        .unwrap();
        seed(&self.root().join(HISTORY), "segundo");
        fs::write(self.intent(), json!({"generation": GENERATION}).to_string()).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.root().join(name)).unwrap()
    }

    fn marker(&self) -> Option<String> {
        History::open_read(&self.root().join(HISTORY))
            .unwrap()?
            .ban_reason(PROVIDER, MODEL, "")
            .unwrap()
    }
}

fn write_config(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(PROVIDERS), DEFAULT_PROVIDERS).unwrap();
    fs::write(dir.join(POLICY), DEFAULT_POLICY).unwrap();
}

fn seed(path: &Path, reason: &str) {
    History::open(path)
        .unwrap()
        .ban_model(PROVIDER, MODEL, "", Some(reason))
        .unwrap();
}

fn expect(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_interrupted_replacement_is_recovered_before_the_next_command() {
    let sandbox = Sandbox::new();
    write_config(&sandbox.root());
    sandbox.interrupted_replacement();
    fs::write(sandbox.root().join(POLICY), "{").unwrap();

    expect(&sandbox.validate(), 0);

    assert!(!sandbox.intent().exists());
    assert_eq!(sandbox.read(POLICY), DEFAULT_POLICY.as_bytes());
    assert_eq!(sandbox.marker().as_deref(), Some("primero"));
}

#[test]
fn an_interrupted_replacement_with_missing_config_recovers_and_empty_root_creates_no_lock() {
    let empty = Sandbox::new();
    let output = empty.validate();
    expect(&output, 1);
    let stderr = support::text(&output.stderr);
    assert!(
        stderr.starts_with("error: no hay configuración en "),
        "{stderr}"
    );
    assert!(!empty.root().join("data.lock").exists());

    let sandbox = Sandbox::new();
    sandbox.interrupted_replacement();

    let output = sandbox.validate();
    expect(&output, 0);

    let validated: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(validated["ok"], true);
    assert!(!sandbox.intent().exists());
    assert_eq!(sandbox.read(PROVIDERS), DEFAULT_PROVIDERS.as_bytes());
    assert_eq!(sandbox.read(POLICY), DEFAULT_POLICY.as_bytes());
    assert_eq!(sandbox.marker().as_deref(), Some("primero"));
}
