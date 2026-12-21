mod support;

use std::fs;
use std::process::{Command, Output};

use serde_json::{Value, json};
use support::{clean_orq_command, compile_fake, fixture, text};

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

#[test]
fn antigravity_quota_and_capacity_mark_only_full_windows_without_a_reset() {
    let dir = tempfile::tempdir().unwrap();
    let fake = compile_fake("orq-quota-fake", "agy", &fixture("commands", "fake_cli.rs"));
    let response_path = dir.path().join("agy-usage.jsonl");
    let capacity_path = dir.path().join("capacidad.json");
    let capacity_arg = capacity_path.to_str().unwrap();
    let quota = |buckets: Value| {
        let response = json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {"groups": [{"name": "Claude and GPT models", "buckets": buckets}]}
            }
        });
        fs::write(&response_path, response.to_string()).unwrap();
        let output = orq(&dir)
            .env("PATH", fake.parent().unwrap())
            .env("ORQ_A13_RESPUESTAS", dir.path())
            .args([
                "cuota",
                "--proveedor",
                "antigravity",
                "--capacidad",
                capacity_arg,
            ])
            .output()
            .unwrap();
        success_json(output)
    };

    let reading = quota(json!([
        {"id": "3p-5h", "window": "5h", "remaining_fraction": 1.0, "reset_time": null},
        {"id": "3p-weekly", "window": "weekly", "remaining_fraction": 1.0, "reset_time": "2030-01-08T01:00:00Z"},
        {"id": "other", "window": "weekly", "remaining_fraction": 0.75, "reset_time": null}
    ]));
    let budget = &reading["presupuestos"]["antigravity-3p"];
    assert_eq!(budget["restante_pct"], json!(75.0));
    assert_eq!(budget["bloqueado"], false);
    for windows in [&reading["lectura"]["medidores"], &budget["ventanas"]] {
        assert_eq!(windows[0]["sin_empezar"], true);
        assert_eq!(windows[0]["restante_pct"], json!(100.0));
        assert!(windows[0]["reset"].is_null());
        assert!(windows[1].get("sin_empezar").is_none());
        assert!(windows[2].get("sin_empezar").is_none());
    }

    let mut saved: Value = serde_json::from_slice(&fs::read(&capacity_path).unwrap()).unwrap();
    assert_eq!(&saved["presupuestos"]["antigravity-3p"], budget);
    saved["presupuestos"]["antigravity-3p"]["ventanas"][0]
        .as_object_mut()
        .unwrap()
        .remove("sin_empezar");
    fs::write(&capacity_path, saved.to_string()).unwrap();
    let capacity = success_json(
        orq(&dir)
            .args([
                "capacidad",
                "--orquestador",
                "claude/claude-opus-5-5",
                "--capacidad",
                capacity_arg,
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(&capacity["presupuestos"]["antigravity-3p"], budget);

    let refreshed = quota(json!([
        {"id": "3p-5h", "window": "5h", "remaining_fraction": 0.6, "reset_time": "2030-01-01T06:00:00Z"}
    ]));
    assert!(
        refreshed["lectura"]["medidores"][0]
            .get("sin_empezar")
            .is_none()
    );
    let saved: Value = serde_json::from_slice(&fs::read(&capacity_path).unwrap()).unwrap();
    assert!(
        saved["presupuestos"]["antigravity-3p"]["ventanas"][0]
            .get("sin_empezar")
            .is_none()
    );
}

fn success_json(output: Output) -> Value {
    assert!(output.status.success(), "{}", text(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}
