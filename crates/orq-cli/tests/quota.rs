mod support;

use std::process::Command;

use support::{clean_orq_command, fixture, text};

fn orq(dir: &tempfile::TempDir) -> Command {
    let mut command = clean_orq_command();
    command
        .current_dir(dir.path())
        .env("ORQ_DATA_DIR", dir.path().join("datos"))
        .env("PATH", dir.path())
        .arg("--config")
        .arg(fixture("commands", "proveedores.json"))
        .arg("--politica")
        .arg(fixture("selection", "politica.json"))
        .arg("--db")
        .arg(dir.path().join("historico.sqlite3"));
    command
}

#[test]
fn quota_suggests_the_budget_flag_on_stderr_and_exits_two() {
    let dir = tempfile::tempdir().unwrap();
    for (provider, expected) in [
        (
            "codex-suscripcion",
            "error: proveedor desconocido: codex-suscripcion; es un presupuesto de codex: usa --presupuesto codex-suscripcion o --proveedor codex\n",
        ),
        ("desconocido", "error: proveedor desconocido: desconocido\n"),
    ] {
        let output = orq(&dir)
            .args(["cuota", "--proveedor", provider])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(text(&output.stderr), expected);
    }
}
