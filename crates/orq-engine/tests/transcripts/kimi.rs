use orq_core::projection::WorkerRole;
use serde_json::json;

use super::{Case, LAUNCH, at, context, envelope, event, fixture, io, offset_of, run};

const SESSION: &str = "example_55555555-5555-4555-8555-555555555555";

fn case() -> Case {
    let home = fixture("kimi/home");
    let stdout = fixture("kimi/stdout.jsonl");
    let wire = home
        .join("sessions/wd_demo")
        .join(SESSION)
        .join("agents/main/wire.jsonl");
    let mut case = Case::new(
        "kimi-cli",
        run("kimi-cli", stdout.clone(), Some(SESSION)),
        io(&[("KIMI_CODE_HOME", &home)], None),
        context("kimi", LAUNCH, WorkerRole::Review, "kimi-demo"),
    );
    let base = envelope(&case.context);
    let said =
        |speaker: &str, text: &str| json!({"speaker": speaker, "text": text, "provisional": false});
    case.projection = vec![
        event(
            &base,
            "tool:call_demo_kimi",
            "tool_use",
            json!({"callId": "call_demo_kimi", "name": "Read", "inputSummary": "src/main.rs", "console": null}),
        ),
        event(
            &base,
            "tool:call_demo_kimi:result",
            "tool_result",
            json!({"callId": "call_demo_kimi", "output": "fn main() {}", "isError": false}),
        ),
        event(
            &base,
            format!(
                "stdout:{}",
                offset_of(&stdout, r#"{"role":"assistant","content""#)
            ),
            "message",
            said("assistant", "Lectura terminada."),
        ),
        at(
            event(
                &base,
                format!("wire:{}", offset_of(&wire, r#"{"type":"turn.prompt""#)),
                "message",
                said("user", "Lee src/main.rs"),
            ),
            "2026-01-02T10:00:01Z",
        ),
        at(
            event(
                &base,
                format!("wire:{}", offset_of(&wire, r#"{"type":"turn.ended""#)),
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": null, "exitCode": null}),
            ),
            "2026-01-02T10:00:09Z",
        ),
    ];
    case.sources = vec![("stdout", stdout), ("wire", wire)];
    case
}

#[test]
fn kimi_sources_follow_the_contract_and_the_wire_only_fills_gaps() {
    case().check();
}

#[test]
fn kimi_wire_tool_events_share_the_stdout_keys() {
    let observed = case().observe();
    for key in ["tool:call_demo_kimi", "tool:call_demo_kimi:result"] {
        let projections = observed.iter().filter(|item| item.dedup_key == key).count();
        assert_eq!(projections, 2, "{key}");
    }
}
