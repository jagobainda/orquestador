use orq_core::projection::WorkerRole;
use serde_json::json;

use super::{
    Case, Feed, LAUNCH, WHOLE, context, envelope, event, fixture, io, offset_of, project,
    read_in_chunks, run, view,
};

const THREAD: &str = "33333333-3333-4333-8333-333333333333";

fn key(native: &str) -> String {
    format!("{THREAD}:{native}")
}

fn case() -> Case {
    let home = fixture("codex/home");
    let stdout = fixture("codex/stdout.jsonl");
    let mut case = Case::new(
        "codex-cli",
        run("codex-cli", stdout.clone(), Some(THREAD)),
        io(&[("CODEX_HOME", &home)], None),
        context("codex", LAUNCH, WorkerRole::Implementation, "codex-demo"),
    );
    case.sources = vec![
        ("stdout", stdout.clone()),
        (
            "rollout",
            home.join("sessions/2026/01/02")
                .join(format!("rollout-2026-01-02T10-00-00-{THREAD}.jsonl")),
        ),
    ];
    let base = envelope(&case.context);
    case.projection = vec![
        event(
            &base,
            key("thread.started"),
            "status",
            json!({"state": "running", "detail": null}),
        ),
        event(
            &base,
            key("item_1"),
            "tool_use",
            json!({"callId": "item_1", "name": "command_execution", "inputSummary": "cat src/main.rs", "console": {"command": "cat src/main.rs", "description": null, "background": false}}),
        ),
        event(
            &base,
            key("item_1:result"),
            "tool_result",
            json!({"callId": "item_1", "output": "fn main() {}\n", "isError": false}),
        ),
        event(
            &base,
            key("item_2"),
            "message",
            json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
        ),
        event(
            &base,
            format!(
                "stdout:{}",
                offset_of(&stdout, r#"{"type":"turn.completed""#)
            ),
            "result",
            json!({"scope": "turn", "outcome": "succeeded", "summary": null, "exitCode": null}),
        ),
    ];
    case
}

#[test]
fn codex_sources_follow_the_contract_and_keep_stdout_as_the_only_content_projection() {
    case().check();
}

#[test]
fn codex_provisional_updates_get_record_keys_and_are_replaced_by_the_canonical_message() {
    let observed = case().observe();
    let updates: Vec<_> = observed
        .iter()
        .filter(|item| item.event.id == key("item_2"))
        .map(|item| (item.dedup_key.clone(), view(item)["content"].clone()))
        .collect();
    let stdout = fixture("codex/stdout.jsonl");
    let record_key = |text: &str| format!("stdout:{}", offset_of(&stdout, text));
    assert_eq!(
        updates,
        [
            (
                record_key(
                    r#"{"type":"item.updated","item":{"id":"item_2","type":"agent_message","text":"Lectura"}"#
                ),
                json!({"speaker": "assistant", "text": "Lectura", "provisional": true}),
            ),
            (
                record_key(
                    r#"{"type":"item.updated","item":{"id":"item_2","type":"agent_message","text":"Lectura termi"}"#
                ),
                json!({"speaker": "assistant", "text": "Lectura termi", "provisional": true}),
            ),
            (
                key("item_2"),
                json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
            ),
        ]
    );
}

#[test]
fn codex_rollout_supplies_the_projection_when_stdout_never_announced_the_thread() {
    let case = case();
    let rollout = case.feeds().remove(1);
    let feeds = [
        Feed {
            identity: "stdout".into(),
            bytes: b"Codex sin salida JSON\n".to_vec(),
        },
        rollout,
    ];
    let observed = read_in_chunks(case.adapter, &feeds, WHOLE, case.context.clone());
    let ids: Vec<_> = project(&observed)
        .iter()
        .map(|projected| projected["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["1", "3", "4", "5", "6", "7"].map(key));
}
