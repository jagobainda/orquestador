use std::fs;

use orq_core::event::{ConsoleOutcome, EventBody, INPUT_SUMMARY_LIMIT, TEXT_LIMIT};
use orq_core::projection::WorkerRole;
use serde_json::{Value, json};

use super::{
    Case, Feed, Tail, WHOLE, assert_bounded_and_redacted, at, context, envelope, event, fixture,
    io, normalize, project, read_in_chunks, record, run, with,
};

const SESSION: &str = "11111111-1111-4111-8111-111111111111";

fn uuid(suffix: u32) -> String {
    format!("aaaaaaaa-aaaa-4aaa-8aaa-{suffix:012}")
}

fn block(suffix: u32, index: u32) -> String {
    format!("{}:{index}", uuid(suffix))
}

fn case() -> Case {
    let home = fixture("claude/home");
    let project = home.join("projects").join("C--proyectos-demo");
    let subagents = project.join(SESSION).join("subagents");
    let mut case = Case::new(
        "claude-cli",
        run("claude-cli", fixture("claude/stdout.jsonl"), Some(SESSION)),
        io(&[("CLAUDE_CONFIG_DIR", &home)], None),
        context("claude", "root", WorkerRole::Orchestrator, "claude-demo"),
    );
    case.sources = vec![
        ("stdout", fixture("claude/stdout.jsonl")),
        ("session", project.join(format!("{SESSION}.jsonl"))),
        ("subagent:hijo1", subagents.join("agent-hijo1.jsonl")),
        ("subagent:nieto1", subagents.join("agent-nieto1.jsonl")),
    ];
    case.projection = projection(&envelope(&case.context));
    case
}

fn said(speaker: &str, text: &str) -> Value {
    json!({"speaker": speaker, "text": text, "provisional": false})
}

fn state(state: &str, detail: Option<&str>) -> Value {
    json!({"state": state, "detail": detail})
}

fn projection(root: &Value) -> Vec<Value> {
    let child = |agent: &str, parent: &str, model: Option<&str>| {
        with(
            root,
            json!({"agentId": agent, "parentAgentId": parent, "role": null, "model": model, "effort": null}),
        )
    };
    let hijo = |model| child("task:hijo1", "root", model);
    let nieto = |model| child("task:nieto1", "task:hijo1", model);
    vec![
        event(root, uuid(1), "status", state("running", None)),
        event(
            root,
            block(2, 0),
            "message",
            said("user", "Revisa src/main.rs"),
        ),
        at(
            event(
                root,
                block(3, 1),
                "tool_use",
                json!({"callId": "toolu_hijo", "name": "Agent", "inputSummary": r#"{"description":"Revisa el archivo","prompt":"Revisa src/main.rs a fondo"}"#, "console": null}),
            ),
            "2026-01-02T10:00:03Z",
        ),
        event(
            &hijo(None),
            uuid(4),
            "status",
            state("running", Some("Revisa el archivo")),
        ),
        event(
            root,
            block(5, 0),
            "tool_result",
            json!({"callId": "toolu_hijo", "output": "Subagente iniciado", "isError": false}),
        ),
        at(
            event(
                &hijo(Some("claude-hijo")),
                block(6, 0),
                "tool_use",
                json!({"callId": "toolu_nieto", "name": "Agent", "inputSummary": "Lee src/main.rs", "console": null}),
            ),
            "2026-01-02T10:00:06Z",
        ),
        event(
            &nieto(None),
            uuid(7),
            "status",
            state("running", Some("Lee el archivo")),
        ),
        at(
            event(
                &nieto(Some("claude-nieto")),
                block(8, 0),
                "tool_use",
                json!({"callId": "toolu_read", "name": "Read", "inputSummary": "src/main.rs", "console": null}),
            ),
            "2026-01-02T10:00:08Z",
        ),
        event(
            &nieto(None),
            block(9, 0),
            "tool_result",
            json!({"callId": "toolu_read", "output": "fn main() {}", "isError": false}),
        ),
        event(
            &nieto(None),
            uuid(10),
            "status",
            state("completed", Some("Lectura hecha")),
        ),
        at(
            event(
                &hijo(Some("claude-hijo")),
                block(11, 0),
                "message",
                said("assistant", "Revisión terminada"),
            ),
            "2026-01-02T10:00:11Z",
        ),
        event(&hijo(None), uuid(12), "status", state("completed", None)),
        at(
            event(
                root,
                block(14, 0),
                "message",
                said("assistant", "Todo revisado."),
            ),
            "2026-01-02T10:00:14Z",
        ),
        event(
            root,
            uuid(15),
            "result",
            json!({"scope": "turn", "outcome": "succeeded", "summary": "Todo revisado.", "exitCode": null}),
        ),
        at(
            event(
                &hijo(None),
                block(20, 0),
                "message",
                said("user", "Revisa src/main.rs a fondo"),
            ),
            "2026-01-02T10:00:04Z",
        ),
        at(
            event(
                &nieto(None),
                block(21, 0),
                "message",
                said("user", "Lee src/main.rs"),
            ),
            "2026-01-02T10:00:07Z",
        ),
    ]
}

#[test]
fn claude_sources_follow_the_contract_and_attribute_nested_native_tasks() {
    case().check();
}

#[test]
fn claude_crlf_lines_normalize_like_lf_lines() {
    let case = case();
    let crlf: Vec<Feed> = case
        .feeds()
        .into_iter()
        .map(|feed| Feed {
            bytes: String::from_utf8(feed.bytes)
                .unwrap()
                .replace("\r\n", "\n")
                .replace('\n', "\r\n")
                .into_bytes(),
            ..feed
        })
        .collect();
    let observed = read_in_chunks(case.adapter, &crlf, WHOLE, case.context.clone());
    assert_eq!(project(&observed), case.projection);
}

#[test]
fn claude_replaced_session_file_is_reread_without_duplicating_known_rows() {
    let case = case();
    let original = fs::read_to_string(&case.sources[1].1).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    fs::write(&path, &original).unwrap();
    let mut context = case.context.clone();
    let mut tail = Tail::at("session", 0);
    let mut observed = normalize(case.adapter, &mut context, &tail.poll(&path));
    let known = project(&observed);

    let compacted = format!(
        r#"{{"type":"user","message":{{"role":"user","content":"Resumen compactado"}},"uuid":"{}","timestamp":"2026-01-02T10:00:20.000Z","sessionId":"{SESSION}"}}"#,
        uuid(40)
    );
    let kept: Vec<&str> = original.lines().skip(1).take(2).collect();
    fs::write(&path, format!("{compacted}\n{}\n", kept.join("\n"))).unwrap();
    observed.extend(normalize(case.adapter, &mut context, &tail.poll(&path)));

    let mut expected = known;
    expected.push(at(
        event(
            &envelope(&case.context),
            block(40, 0),
            "message",
            said("user", "Resumen compactado"),
        ),
        "2026-01-02T10:00:20Z",
    ));
    assert_eq!(project(&observed), expected);
}

#[test]
fn claude_texts_and_tool_payloads_are_redacted_and_bounded() {
    let case = case();
    let secret = format!("clave sk-{}", "C".repeat(24));
    let long = format!("{}{secret}", "x".repeat(TEXT_LIMIT - 12));
    let line = json!({
        "type": "user",
        "uuid": uuid(50),
        "message": {"content": [
            {"type": "tool_result", "tool_use_id": "toolu_secreto", "content": long},
            {"type": "text", "text": secret},
        ]},
    });
    let mut context = case.context.clone();
    let observed = normalize(
        case.adapter,
        &mut context,
        &[record("stdout", 0, line.to_string().as_bytes())],
    );
    assert_eq!(observed.len(), 2);
    assert_bounded_and_redacted(&observed);
}

#[test]
fn background_commands_close_once_under_the_original_agent() {
    let adapter = case().adapter;
    let lines = include_str!("fixtures/claude/background.jsonl");
    let records: Vec<_> = lines
        .lines()
        .enumerate()
        .map(|(index, line)| record("stdout", index as u64, line.as_bytes()))
        .collect();
    for (owner, role) in [
        ("root", WorkerRole::Orchestrator),
        (super::LAUNCH, WorkerRole::Implementation),
    ] {
        let mut context = context("claude", owner, role, "claude-demo");
        let observed = normalize(adapter, &mut context, &records);
        let ended: Vec<_> = observed
            .iter()
            .filter_map(|item| match &item.event.body {
                EventBody::ConsoleEnded(ended) => Some((&item.event, ended)),
                _ => None,
            })
            .collect();
        assert_eq!(ended.len(), 2);
        let (root, root_end) = ended[0];
        assert_eq!(root.agent_id, owner);
        assert_eq!(root.timestamp.to_rfc3339(), "2026-01-02T10:00:03+00:00");
        assert_eq!(root_end.call_id, "shell_root");
        assert_eq!(root_end.outcome, ConsoleOutcome::Succeeded);
        assert_eq!(root_end.duration_ms, Some(2000));
        let (child, child_end) = ended[1];
        assert_eq!(child.agent_id, "task:child1");
        assert_eq!(child.parent_agent_id.as_deref(), Some(owner));
        assert_eq!(child_end.call_id, "shell_child");
        assert_eq!(child_end.outcome, ConsoleOutcome::Failed);
        assert_eq!(child_end.exit_code, Some(2));
        assert_eq!(child_end.duration_ms, Some(140));
        assert!(
            observed
                .iter()
                .all(|item| !item.event.agent_id.contains("task_shell"))
        );
        assert!(context.consoles.is_empty());
        assert!(context.held.is_empty());
    }
}

#[test]
fn console_payloads_redact_secrets_and_bound_multibyte_commands() {
    let case = case();
    let secret = format!("sk-{}", "A".repeat(24));
    let line = json!({
        "type": "assistant", "message": {"content": [{
            "type": "tool_use", "id": "shell", "name": "PowerShell",
            "input": {"command": format!("{secret} {}", "é".repeat(INPUT_SUMMARY_LIMIT)), "description": secret}
        }]}
    });
    let observed = normalize(
        case.adapter,
        &mut case.context.clone(),
        &[record("stdout", 0, line.to_string().as_bytes())],
    );
    let EventBody::ToolUse(tool) = &observed[0].event.body else {
        panic!("tool_use expected");
    };
    let console = tool.console.as_ref().unwrap();
    assert!(console.command.starts_with("[redactado] "));
    assert_eq!(console.command.len(), INPUT_SUMMARY_LIMIT);
    assert_eq!(console.description.as_deref(), Some("[redactado]"));
    assert!(!console.background);
}

#[test]
fn only_background_local_bash_tasks_close_on_supported_terminal_states() {
    let adapter = case().adapter;
    for (background, task_type, subtype, details, expected) in [
        (
            true,
            "local_bash",
            "task_updated",
            json!({"patch": {"status": "killed"}}),
            Some(ConsoleOutcome::Canceled),
        ),
        (
            true,
            "local_bash",
            "task_notification",
            json!({"status": "stopped"}),
            Some(ConsoleOutcome::Canceled),
        ),
        (
            false,
            "local_bash",
            "task_notification",
            json!({"status": "completed"}),
            None,
        ),
        (
            true,
            "local_agent",
            "task_updated",
            json!({"patch": {"status": "completed"}}),
            None,
        ),
        (
            true,
            "local_bash",
            "task_updated",
            json!({"patch": {"status": "unknown"}}),
            None,
        ),
    ] {
        let lines = [
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "shell", "name": "Bash", "input": {"command": "echo hola", "run_in_background": background}}]}}),
            json!({"type": "system", "subtype": "task_started", "task_type": task_type, "task_id": "job1", "tool_use_id": "shell"}),
            with(
                &details,
                json!({"type": "system", "subtype": subtype, "task_id": "job1"}),
            ),
            json!({"type": "system", "subtype": "session_state_changed", "state": "idle"}),
        ];
        let records = lines
            .iter()
            .enumerate()
            .map(|(index, line)| record("stdout", index as u64, line.to_string().as_bytes()))
            .collect::<Vec<_>>();
        let mut context = context("claude", "root", WorkerRole::Orchestrator, "claude-demo");
        let ended = normalize(adapter, &mut context, &records)
            .into_iter()
            .find_map(|item| match item.event.body {
                EventBody::ConsoleEnded(ended) => Some(ended.outcome),
                _ => None,
            });
        assert_eq!(ended, expected, "{lines:?}");
    }
}
