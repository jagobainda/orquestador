use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orq_core::config::Integration;
use orq_core::event::{EventBody, TEXT_LIMIT};
use serde_json::{Value, json};

use super::transcript::{CORRELATION_LIMIT, project_slug};
use super::{Adapter, DESCRIPTOR, QUOTA_ARGS, parse_usage};
use crate::providers::contract::{self, FakeIo, LAUNCH_ID, output, provider_contract};
use crate::providers::{
    AdapterError, CommandRequest, LaunchRequest, LaunchSpec, NativeSpec, ObservedRun, ProbeRequest,
    ProcessSpec, ProviderAdapter, SessionMetadata, TranscriptLocation, TranscriptSource,
    WorkerExit, WorkerOutcome,
};

provider_contract!(Adapter);

const WORKER: &str = include_str!("fixtures/worker.stream.jsonl");
const ORCHESTRATOR: &str = include_str!("fixtures/orchestrator.stream.jsonl");
const SESSION: &str = include_str!("fixtures/session.jsonl");
const SUBAGENT: &str = include_str!("fixtures/subagent.jsonl");
const ROOT_SESSION: &str = "11111111-1111-4111-8111-111111111111";
const WORKER_SESSION: &str = "22222222-2222-4222-8222-222222222222";
const TASK: &str = "a0123456789abcdef0";
const NOTE: &str = "Comprueba modelo y esfuerzo efectivos en los metadatos de la tarea; el alias puede resolver a otra versión. Revisión: sin herramientas de edición.";
const UNKNOWN: &str = "sin usage_report: tratar la cuota como desconocida, no como libre";
const NO_LIMITS: &str = "rate_limits vacío o null: no prueba capacidad ilimitada";
const STREAM_ARGS: [&str; 6] = [
    "-p",
    "--model",
    "modelo-1",
    "--output-format",
    "stream-json",
    "--verbose",
];
const USAGE_REPORT: &str = r#"{"type":"assistant","usage_report":{"session":{"total_cost_usd":0},"rate_limits":{"limits":[{"kind":"session","group":"session","percent":19,"resets_at":"2026-11-05T21:30:00+00:00","scope":null,"severity":"normal","is_active":true},{"kind":"weekly_all","group":"weekly","percent":3,"resets_at":"2026-11-12T15:00:00+00:00","scope":null,"severity":"normal","is_active":false},{"kind":"weekly_model","group":"weekly","percent":96,"resets_at":null,"scope":"opus","severity":"warning","is_active":false}],"extra_usage":{"is_enabled":true}}}}"#;

fn cli() -> Integration {
    contract::integration_config("claude-cli", "claude")
}

fn agent() -> Integration {
    contract::integration_for(&DESCRIPTOR.integrations[0])
}

fn launch() -> String {
    format!("launch:{LAUNCH_ID}")
}

fn uuid(suffix: u32) -> String {
    format!("aaaaaaaa-aaaa-4aaa-8aaa-{suffix:012}")
}

fn usage(stdout: &str) -> FakeIo {
    FakeIo::default().command("claude", &QUOTA_ARGS, Ok(output(0, stdout, "")))
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn probe_native_follows_solo_desde_without_running_anything() {
    let mut restricted = agent();
    restricted.solo_desde = Some("claude".into());
    let open = agent();
    let pending = json!({"ok": null, "detalle": "comprobar en la sesión: esquema real de la herramienta Agent"});
    for (integration, orchestrator, expected) in [
        (
            &restricted,
            Some("codex"),
            json!({"ok": false, "detalle": "solo disponible con orquestador claude"}),
        ),
        (&restricted, Some("claude"), pending.clone()),
        (&restricted, None, pending.clone()),
        (&open, Some("codex"), pending.clone()),
    ] {
        let request = ProbeRequest {
            orchestrator: orchestrator.map(str::to_owned),
        };
        contract::assert_probe(
            &Adapter,
            integration,
            &request,
            &FakeIo::default(),
            expected,
        );
    }
}

#[test]
fn probe_cli_reports_version_failure_and_missing_executable() {
    let request = ProbeRequest::default();
    let installed = FakeIo::default().command(
        "claude",
        &["--version"],
        Ok(output(0, "2.1.334 (Claude Code)\n", "")),
    );
    contract::assert_probe(
        &Adapter,
        &cli(),
        &request,
        &installed,
        json!({"ok": true, "version": "2.1.334 (Claude Code)", "detalle": null}),
    );
    let broken =
        FakeIo::default().command("claude", &["--version"], Ok(output(1, "", " fallo \n")));
    contract::assert_probe(
        &Adapter,
        &cli(),
        &request,
        &broken,
        json!({"ok": false, "version": null, "detalle": "fallo"}),
    );
    contract::assert_probe(
        &Adapter,
        &cli(),
        &request,
        &FakeIo::default(),
        json!({"ok": false, "detalle": "no se encuentra 'claude' en PATH"}),
    );
}

#[test]
fn native_launch_returns_agent_parameters_with_alias_and_effort() {
    let mut request = contract::launch_request(false);
    request.alias = Some("opus".into());
    let spec = NativeSpec {
        tool: "Agent".into(),
        model: "opus".into(),
        effort: Some("high".into()),
        note: NOTE.into(),
    };
    contract::assert_native_launch(&Adapter, &agent(), &request, &FakeIo::default(), &spec);
    assert_eq!(
        serde_json::to_string(&spec).unwrap(),
        format!(r#"{{"herramienta":"Agent","model":"opus","effort":"high","nota":"{NOTE}"}}"#)
    );
    request.alias = Some(String::new());
    request.effort = None;
    let plain = NativeSpec {
        model: "modelo-1".into(),
        effort: None,
        ..spec
    };
    contract::assert_native_launch(&Adapter, &agent(), &request, &FakeIo::default(), &plain);
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        json!({"herramienta": "Agent", "model": "modelo-1", "nota": NOTE})
    );
    assert_eq!(
        Adapter.input(&LaunchSpec::Native(plain), "brief"),
        Err(AdapterError::Unsupported)
    );
}

#[test]
fn cli_launch_streams_json_and_translates_effort_and_permissions() {
    let fake = FakeIo::default();
    let brief = "Implementa la pista.\nCon acentos: áéíóú.";
    let extra = [
        std::env::temp_dir().join("orq-contract").join("extra uno"),
        std::env::temp_dir().join("orq-contract").join("extra-dos"),
    ];
    let [first, second] = extra.each_ref().map(|dir| dir.to_str().unwrap());
    let assert_args = |request: &LaunchRequest, tail: &[&str]| {
        let expected = ProcessSpec {
            args: STREAM_ARGS
                .iter()
                .chain(tail)
                .map(|arg| arg.to_string())
                .collect(),
            ..contract::process_spec("claude")
        };
        contract::assert_process_launch(
            &Adapter,
            &cli(),
            request,
            &fake,
            brief,
            &expected,
            brief.as_bytes(),
        );
    };
    let write = contract::launch_request(false);
    assert_args(&write, &["--effort", "high"]);
    assert_args(
        &contract::launch_request(true),
        &["--effort", "high", "--permission-mode", "plan"],
    );
    let unsandboxed = LaunchRequest {
        unsandboxed_authorized: true,
        extra_dirs: extra.to_vec(),
        ..write.clone()
    };
    assert_args(
        &unsandboxed,
        &[
            "--effort",
            "high",
            "--dangerously-skip-permissions",
            "--add-dir",
            first,
            "--add-dir",
            second,
        ],
    );
    let review = LaunchRequest {
        effort: Some(String::new()),
        ..LaunchRequest {
            unsandboxed_authorized: true,
            ..contract::launch_request(true)
        }
    };
    assert_args(&review, &["--permission-mode", "plan"]);
    let mut undeclared = cli();
    undeclared.ejecutable = None;
    assert_eq!(
        Adapter.command(&undeclared, &write, &fake.io()),
        Err(AdapterError::InvalidRequest(
            "la integración claude-cli no declara 'ejecutable'".into()
        ))
    );
    assert!(fake.commands_run().is_empty());
}

#[test]
fn quota_reads_usage_report_meters_and_extra_usage() {
    let fake = usage(&format!("no json\n{USAGE_REPORT}\n"));
    let snapshot = Adapter.quota(&cli(), &fake.io()).unwrap().unwrap();
    let expected = json!({
        "proveedor": "claude",
        "fuente": "claude-usage",
        "hora": "2026-12-02T18:00:00+00:00",
        "medidores": [
            {"id": "session", "grupo": "session", "scope": null, "consumido_pct": 19, "restante_pct": 81, "reset": "2026-11-05T21:30:00+00:00", "severidad": "normal", "bloqueado": false},
            {"id": "weekly_all", "grupo": "weekly", "scope": null, "consumido_pct": 3, "restante_pct": 97, "reset": "2026-11-12T15:00:00+00:00", "severidad": "normal", "bloqueado": false},
            {"id": "weekly_model", "grupo": "weekly", "scope": "opus", "consumido_pct": 96, "restante_pct": 4, "reset": null, "severidad": "warning", "bloqueado": false}
        ],
        "avisos": [],
        "uso_extra": {"habilitado": true, "nota": "presupuesto distinto; no es cuota incluida"}
    });
    assert_eq!(
        serde_json::to_string(&snapshot).unwrap(),
        expected.to_string()
    );
    contract::assert_quota(&Adapter, &cli(), &fake, Ok(Some(snapshot)));
    let requests = fake.commands_run();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| *request
        == CommandRequest {
            executable: "claude".into(),
            args: QUOTA_ARGS.map(String::from).to_vec(),
            timeout: Duration::from_secs(60),
            ..CommandRequest::default()
        }));
}

#[test]
fn quota_keeps_number_types_blocks_full_meters_and_uses_the_last_report() {
    let stdout = concat!(
        r#"{"usage_report":{"rate_limits":{"limits":[{"kind":"viejo","percent":1}]}}}"#,
        "\n",
        r#"{"message":{"usage_report":{"rate_limits":{"limits":[{"kind":"a","percent":19.5},{"kind":"b","percent":100},{"kind":"c","percent":150.0},{"kind":"d","percent":"50"},{"kind":"e"},"x"]}}}}"#,
        "\n",
        r#"{"usage_report":{},"message":"texto"}"#,
        "\n",
    );
    let snapshot = parse_usage(stdout, "hora".into());
    let meter = |id: &str, consumed: Value, remaining: Value, blocked: bool| json!({"id": id, "grupo": null, "scope": null, "consumido_pct": consumed, "restante_pct": remaining, "reset": null, "severidad": null, "bloqueado": blocked});
    assert_eq!(
        serde_json::to_value(&snapshot.meters).unwrap(),
        json!([
            meter("a", json!(19.5), json!(80.5), false),
            meter("b", json!(100), json!(0), true),
            meter("c", json!(150.0), json!(0), true),
        ])
    );
    assert!(snapshot.warnings.is_empty());
    assert_eq!(snapshot.extra_usage, None);
}

#[test]
fn quota_without_report_or_limits_is_unknown() {
    for (stdout, warning) in [
        (r#"{"type":"result"}"#, UNKNOWN),
        ("", UNKNOWN),
        ("[]\n42\n{\"usage_report\":[1]}", UNKNOWN),
        (r#"{"usage_report":{"rate_limits":null}}"#, NO_LIMITS),
        (
            r#"{"usage_report":{"session":{"total_cost_usd":0}}}"#,
            NO_LIMITS,
        ),
        (
            r#"{"usage_report":{"rate_limits":{"limits":[],"extra_usage":{}}}}"#,
            NO_LIMITS,
        ),
    ] {
        let fake = usage(stdout);
        contract::assert_unknown_quota(&Adapter, &cli(), &fake);
        let snapshot = Adapter.quota(&cli(), &fake.io()).unwrap().unwrap();
        assert_eq!(snapshot.warnings, [warning], "{stdout}");
        assert_eq!(snapshot.extra_usage, None);
    }
}

#[test]
fn quota_deadline_is_unknown_and_missing_cli_is_an_error() {
    let stalled = FakeIo::default().command(
        "claude",
        &QUOTA_ARGS,
        Err(AdapterError::Timeout("sin respuesta en 60 s".into())),
    );
    contract::assert_unknown_quota(&Adapter, &cli(), &stalled);
    assert_eq!(
        Adapter
            .quota(&cli(), &stalled.io())
            .unwrap()
            .unwrap()
            .warnings,
        ["/usage: sin respuesta en 60 s; tratar la cuota como desconocida, no como libre"]
    );
    contract::assert_quota(
        &Adapter,
        &cli(),
        &FakeIo::default(),
        Err(AdapterError::Unavailable(
            "no se encuentra 'claude' en PATH".into(),
        )),
    );
    contract::assert_quota(&Adapter, &agent(), &FakeIo::default(), Ok(None));
}

#[test]
fn metadata_records_the_worker_session_from_the_first_init() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "claude-cli");
    write(
        &run.stdout,
        &format!(
            "{WORKER}{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"otra\",\"model\":\"otro\"}}\n"
        ),
    );
    let expected = json!({"sesion": WORKER_SESSION, "modelo": "claude-demo"});
    contract::assert_metadata(
        &Adapter,
        &run,
        &FakeIo::default(),
        Ok(Some(SessionMetadata(expected.as_object().unwrap().clone()))),
    );
    write(
        &run.stdout,
        "texto libre\n{\"type\":\"result\",\"session_id\":\"x\"}\n{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"\"}\n",
    );
    contract::assert_metadata(&Adapter, &run, &FakeIo::default(), Ok(None));
    let native = contract::observed_run(dir.path(), "claude-agent");
    contract::assert_metadata(&Adapter, &native, &FakeIo::default(), Ok(None));
    std::fs::remove_file(&run.stdout).unwrap();
    assert!(matches!(
        Adapter.metadata(&run, &FakeIo::default().io()),
        Err(AdapterError::Unavailable(_))
    ));
}

#[test]
fn worker_writes_its_own_report_and_results_are_not_reclassified() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "claude-cli");
    write(&run.stdout, WORKER);
    contract::assert_final_report(&Adapter, &run, &FakeIo::default(), Ok(None));
    for state in [WorkerExit::Terminado, WorkerExit::Fallido] {
        contract::assert_classification(
            &Adapter,
            &WorkerOutcome { state, cause: None },
            None,
            Some("informe"),
            None,
        );
    }
}

#[test]
fn project_slug_follows_the_claude_algorithm() {
    assert_eq!(
        project_slug(r"C:\proyectos\demo").as_deref(),
        Some("C--proyectos-demo")
    );
    assert_eq!(
        project_slug(r"C:\Demo X\a_b.c").as_deref(),
        Some("C--Demo-X-a-b-c")
    );
    assert_eq!(
        project_slug("/home/año/😀").as_deref(),
        Some("-home-a-o---")
    );
    assert_eq!(
        project_slug(&"a".repeat(200)).map(|slug| slug.len()),
        Some(200)
    );
    assert_eq!(project_slug(&"a".repeat(201)), None);
}

fn session_run(dir: &Path, cwd: &str, session: Option<&str>) -> ObservedRun {
    ObservedRun {
        cwd: PathBuf::from(cwd),
        session_id: session.map(str::to_owned),
        ..contract::observed_run(dir, "claude-cli")
    }
}

#[test]
fn transcript_sources_verify_the_session_by_slug_then_by_unique_uuid() {
    let dir = tempfile::tempdir().unwrap();
    let projects = dir.path().join(".claude").join("projects");
    let transcript = projects
        .join("C--proyectos-demo")
        .join(format!("{ROOT_SESSION}.jsonl"));
    let subagents = projects
        .join("C--proyectos-demo")
        .join(ROOT_SESSION)
        .join("subagents");
    write(&transcript, SESSION);
    write(&subagents.join(format!("agent-{TASK}.jsonl")), SUBAGENT);
    write(&subagents.join(format!("agent-{TASK}.meta.json")), "{}");
    write(&subagents.join("agent-x.y.jsonl"), "{}");
    let stdout = |run: &ObservedRun| TranscriptSource {
        identity: "stdout".into(),
        priority: 0,
        location: TranscriptLocation::OwnedLog(run.stdout.clone()),
    };
    let found = |run: &ObservedRun| {
        vec![
            stdout(run),
            TranscriptSource {
                identity: "session".into(),
                priority: 1,
                location: TranscriptLocation::ExternalJsonl(transcript.clone()),
            },
            TranscriptSource {
                identity: format!("subagent:{TASK}"),
                priority: 2,
                location: TranscriptLocation::ExternalJsonl(
                    subagents.join(format!("agent-{TASK}.jsonl")),
                ),
            },
        ]
    };
    let home = FakeIo::default().home(dir.path());
    let long = format!(r"C:\{}", "x".repeat(300));
    for cwd in [r"C:\proyectos\demo", r"D:\movido", long.as_str()] {
        let run = session_run(dir.path(), cwd, Some(ROOT_SESSION));
        contract::assert_transcript_sources(&Adapter, &run, &home, &found(&run));
    }
    let configured = FakeIo::default()
        .var(
            "CLAUDE_CONFIG_DIR",
            dir.path().join(".claude").to_str().unwrap(),
        )
        .home(&dir.path().join("otro"));
    let run = session_run(dir.path(), r"C:\proyectos\demo", Some(ROOT_SESSION));
    contract::assert_transcript_sources(&Adapter, &run, &configured, &found(&run));

    write(
        &projects
            .join("D--copia")
            .join(format!("{ROOT_SESSION}.jsonl")),
        SESSION,
    );
    let moved = session_run(dir.path(), r"D:\movido", Some(ROOT_SESSION));
    contract::assert_transcript_sources(&Adapter, &moved, &home, &[stdout(&moved)]);
    contract::assert_transcript_sources(&Adapter, &run, &home, &found(&run));

    let relative = FakeIo::default().var("CLAUDE_CONFIG_DIR", "relativo");
    for (session, fake) in [
        (None, &home),
        (Some("../../secreto"), &home),
        (Some("*"), &home),
        (Some("33333333-3333-4333-8333-333333333333"), &home),
        (Some(ROOT_SESSION), &relative),
        (Some(ROOT_SESSION), &FakeIo::default()),
    ] {
        let run = session_run(dir.path(), r"C:\proyectos\demo", session);
        contract::assert_transcript_sources(&Adapter, &run, fake, &[stdout(&run)]);
    }
}

fn event(id: &str, agent: &str, kind: &str, content: Value) -> Value {
    json!({"id": id, "agentId": agent, "kind": kind, "content": content})
}

#[test]
fn normalize_worker_stream() {
    let agent = launch();
    let read = r"C:\proyectos\demo\src\main.rs";
    let text = "El ejemplo contiene una función main.";
    contract::assert_normalized(
        &Adapter,
        &contract::records("stdout", WORKER),
        &[
            json!({"id": uuid(30), "agentId": agent, "parentAgentId": "root", "role": "implementation", "model": "modelo-1", "effort": "high", "timestampSource": "received", "kind": "status", "content": {"state": "running", "detail": null}}),
            json!({"id": format!("{}:0", uuid(31)), "timestamp": "2026-01-02T10:00:31Z", "timestampSource": "provider", "kind": "tool_use", "content": {"callId": "toolu_demo_worker_read", "name": "Read", "inputSummary": read, "console": null}}),
            event(
                &format!("{}:0", uuid(32)),
                &agent,
                "tool_result",
                json!({"callId": "toolu_demo_worker_read", "output": "fn main() {}", "isError": false}),
            ),
            event(
                &format!("{}:0", uuid(33)),
                &agent,
                "message",
                json!({"speaker": "assistant", "text": text, "provisional": false}),
            ),
            event(
                &uuid(34),
                &agent,
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": text, "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_orchestrator_stream_attributes_forwarded_subagent_events() {
    let root = launch();
    let task = format!("task:{TASK}");
    let child = |id: &str, kind: &str, content: Value, model: Value| json!({"id": id, "agentId": task, "parentAgentId": root, "role": null, "model": model, "effort": null, "kind": kind, "content": content});
    let block = |suffix: u32| format!("{}:0", uuid(suffix));
    contract::assert_normalized(
        &Adapter,
        &contract::records("stdout", ORCHESTRATOR),
        &[
            event(
                &uuid(1),
                &root,
                "status",
                json!({"state": "running", "detail": null}),
            ),
            event(
                &block(2),
                &root,
                "message",
                json!({"speaker": "user", "text": "Hola, lee src/main.rs", "provisional": false}),
            ),
            event(
                &block(3),
                &root,
                "tool_use",
                json!({"callId": "toolu_demo_agent", "name": "Agent", "inputSummary": r#"{"description":"Lee el archivo de ejemplo","prompt":"Lee src/main.rs","subagent_type":"general-purpose","run_in_background":true,"effort":"high"}"#, "console": null}),
            ),
            child(
                &uuid(4),
                "status",
                json!({"state": "running", "detail": "Lee el archivo de ejemplo"}),
                Value::Null,
            ),
            event(
                &block(5),
                &root,
                "tool_result",
                json!({"callId": "toolu_demo_agent", "output": format!("Subagente iniciado. ID {TASK}"), "isError": false}),
            ),
            child(
                &block(7),
                "tool_use",
                json!({"callId": "toolu_demo_native_read", "name": "Read", "inputSummary": r"C:\proyectos\demo\src\main.rs", "console": null}),
                json!("claude-demo"),
            ),
            child(
                &block(8),
                "tool_result",
                json!({"callId": "toolu_demo_native_read", "output": "fn main() {}", "isError": false}),
                Value::Null,
            ),
            child(
                &block(9),
                "message",
                json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
                json!("claude-demo"),
            ),
            json!({"id": block(10), "agentId": root, "kind": "tool_use"}),
            event(
                &block(11),
                &root,
                "tool_result",
                json!({"callId": "toolu_demo_bash", "output": "{\"estado\":\"terminado\",\"codigo_salida\":0}", "isError": false}),
            ),
            child(
                &uuid(12),
                "status",
                json!({"state": "completed", "detail": "Lectura terminada."}),
                Value::Null,
            ),
            event(
                &block(13),
                &root,
                "message",
                json!({"speaker": "assistant", "text": "Hola, el archivo de ejemplo ya está revisado.", "provisional": false}),
            ),
            event(
                &uuid(14),
                &root,
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": "Hola, el archivo de ejemplo ya está revisado.", "exitCode": null}),
            ),
        ],
    );
}

fn dedup_keys(source: &str, text: &str) -> HashSet<String> {
    let mut context = contract::transcript_context("claude");
    contract::records(source, text)
        .iter()
        .flat_map(|record| Adapter.normalize(record, &mut context).unwrap())
        .map(|observed| observed.dedup_key)
        .collect()
}

#[test]
fn normalize_disk_transcripts_share_stdout_keys_and_subagent_identity() {
    let stdout = dedup_keys("stdout", ORCHESTRATOR);
    assert!(dedup_keys("session", SESSION).is_subset(&stdout));
    let subagent = dedup_keys(&format!("subagent:{TASK}"), SUBAGENT);
    assert_eq!(
        subagent.difference(&stdout).collect::<Vec<_>>(),
        [&format!("{}:0", uuid(20))]
    );
    let task = format!("task:{TASK}");
    contract::assert_normalized(
        &Adapter,
        &contract::records("subagent", SUBAGENT),
        &[
            json!({"id": format!("{}:0", uuid(20)), "agentId": task, "parentAgentId": launch(), "timestamp": "2026-01-02T10:00:06Z", "kind": "message", "content": {"speaker": "user", "text": "Lee src/main.rs", "provisional": false}}),
            json!({"id": format!("{}:0", uuid(7)), "agentId": task, "model": "claude-demo", "kind": "tool_use"}),
            json!({"id": format!("{}:0", uuid(8)), "agentId": task, "kind": "tool_result"}),
            json!({"id": format!("{}:0", uuid(9)), "agentId": task, "kind": "message"}),
        ],
    );
}

#[test]
fn normalize_accepts_task_and_agent_tools_and_links_nested_children() {
    let root = launch();
    let id = |suffix: u32| format!("bbbbbbbb-bbbb-4bbb-8bbb-{suffix:012}");
    let lines = [
        format!(
            r#"{{"type":"assistant","uuid":"{}","message":{{"content":[{{"type":"tool_use","id":"call_task","name":"Task","input":{{"prompt":"x","description":"Hijo"}}}}]}}}}"#,
            id(1)
        ),
        format!(
            r#"{{"type":"user","uuid":"{}","message":{{"content":[{{"type":"tool_result","tool_use_id":"call_task","content":[{{"type":"text","text":"iniciado"}},{{"type":"image"}},{{"type":"text","text":"listo"}}]}}]}},"tool_use_result":{{"agentId":"hijo1"}}}}"#,
            id(2)
        ),
        format!(
            r#"{{"type":"assistant","uuid":"{}","parent_tool_use_id":"call_task","message":{{"model":"claude-hijo","content":[{{"type":"thinking","thinking":"razonamiento"}},{{"type":"text","text":"Hecho"}},{{"type":"tool_use","id":"call_nieto","name":"Agent","input":{{}}}}]}}}}"#,
            id(3)
        ),
        format!(
            r#"{{"type":"system","subtype":"task_started","uuid":"{}","task_id":"nieto1","tool_use_id":"call_nieto","description":"Nieto"}}"#,
            id(4)
        ),
        format!(
            r#"{{"type":"assistant","uuid":"{}","parent_tool_use_id":"call_nieto","message":{{"content":[{{"type":"text","text":"Soy el nieto"}}]}}}}"#,
            id(5)
        ),
        format!(
            r#"{{"type":"assistant","uuid":"{}","parent_tool_use_id":"call_huerfana","message":{{"content":"Sin enlace"}}}}"#,
            id(6)
        ),
        format!(
            r#"{{"type":"system","subtype":"task_notification","uuid":"{}","task_id":"nieto1","tool_use_id":"call_nieto","status":"stopped"}}"#,
            id(7)
        ),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("stdout", offset as u64, line))
        .collect();
    let linked = |id: String, agent: &str, parent: &str, kind: &str, content: Value| json!({"id": id, "agentId": agent, "parentAgentId": parent, "kind": kind, "content": content});
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            event(
                &format!("{}:0", id(1)),
                &root,
                "tool_use",
                json!({"callId": "call_task", "name": "Task", "inputSummary": r#"{"prompt":"x","description":"Hijo"}"#, "console": null}),
            ),
            event(
                &format!("{}:0", id(2)),
                &root,
                "tool_result",
                json!({"callId": "call_task", "output": "iniciado\nlisto", "isError": false}),
            ),
            json!({"id": format!("{}:1", id(3)), "agentId": "task:hijo1", "parentAgentId": root, "model": "claude-hijo", "kind": "message", "content": {"speaker": "assistant", "text": "Hecho", "provisional": false}}),
            linked(
                format!("{}:2", id(3)),
                "task:hijo1",
                &root,
                "tool_use",
                json!({"callId": "call_nieto", "name": "Agent", "inputSummary": "{}", "console": null}),
            ),
            linked(
                id(4),
                "task:nieto1",
                "task:hijo1",
                "status",
                json!({"state": "running", "detail": "Nieto"}),
            ),
            linked(
                format!("{}:0", id(5)),
                "task:nieto1",
                "task:hijo1",
                "message",
                json!({"speaker": "assistant", "text": "Soy el nieto", "provisional": false}),
            ),
            linked(
                format!("{}:0", id(6)),
                "task:call_huerfana",
                &root,
                "message",
                json!({"speaker": "assistant", "text": "Sin enlace", "provisional": false}),
            ),
            linked(
                id(7),
                "task:nieto1",
                "task:hijo1",
                "status",
                json!({"state": "canceled", "detail": null}),
            ),
        ],
    );
}

#[test]
fn normalize_session_states_failures_and_ignores_unknown_events() {
    let agent = launch();
    let id = |suffix: u32| format!("cccccccc-cccc-4ccc-8ccc-{suffix:012}");
    let lines = [
        format!(r#"{{"type":"system","subtype":"session_state_changed","state":"requires_action","uuid":"{}"}}"#, id(1)),
        format!(r#"{{"type":"system","subtype":"session_state_changed","state":"idle","uuid":"{}"}}"#, id(2)),
        format!(r#"{{"type":"system","subtype":"session_state_changed","state":"otro","uuid":"{}"}}"#, id(3)),
        r#"{"type":"stream_event","event":{"type":"content_block_delta"}}"#.into(),
        r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool"}}"#.into(),
        r#"{"type":"system","subtype":"task_progress","task_id":"t"}"#.into(),
        r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#.into(),
        format!(r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["[ede_diagnostic] x"],"uuid":"{}"}}"#, id(4)),
        r#"{"type":"user","uuid":"no-uuid","message":{"content":[{"type":"tool_result","tool_use_id":"call_1","content":"denegado","is_error":true}]}}"#.into(),
        format!(r#"{{"type":"assistant","uuid":"{}","message":{{"content":[{{"type":"text","text":"  "}},{{"type":"redacted_thinking"}}]}}}}"#, id(5)),
        format!(r#"{{"type":"result","subtype":"error_max_turns","uuid":"{}"}}"#, id(6)),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("stdout", offset as u64, line))
        .collect();
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            event(
                &id(1),
                &agent,
                "status",
                json!({"state": "awaiting_input", "detail": null}),
            ),
            event(
                &id(2),
                &agent,
                "status",
                json!({"state": "idle", "detail": null}),
            ),
            event(
                &id(4),
                &agent,
                "result",
                json!({"scope": "turn", "outcome": "failed", "summary": null, "exitCode": null}),
            ),
            event(
                "stdout:8:0",
                &agent,
                "tool_result",
                json!({"callId": "call_1", "output": "denegado", "isError": true}),
            ),
            event(
                &id(6),
                &agent,
                "result",
                json!({"scope": "turn", "outcome": "failed", "summary": null, "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_bounds_texts_secrets_and_correlation_state() {
    let secret = format!("clave sk-{}", "B".repeat(20));
    let long = format!("{} {secret}", "x".repeat(TEXT_LIMIT));
    let lines = [
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": long}, {"type": "tool_use", "id": "call_1", "name": "Bash", "input": {"command": "y".repeat(5000)}}]}}),
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "call_1", "content": secret}]}}),
        json!({"type": "result", "result": long}),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("stdout", offset as u64, &line.to_string()))
        .collect();
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            json!({"kind": "message"}),
            json!({"kind": "tool_use"}),
            json!({"kind": "tool_result"}),
            json!({"kind": "result"}),
        ],
    );
    let mut context = contract::transcript_context("claude");
    for index in 0..CORRELATION_LIMIT + 10 {
        let line = json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": format!("call_{index}"), "name": "Agent", "input": {}}]}});
        Adapter
            .normalize(
                &contract::record("stdout", index as u64, &line.to_string()),
                &mut context,
            )
            .unwrap();
    }
    assert_eq!(context.correlation.len(), CORRELATION_LIMIT);
}

#[test]
fn closed_consoles_release_their_state_and_never_hide_later_subagents() {
    let mut context = contract::transcript_context("claude");
    let mut lines = Vec::new();
    for index in 0..CORRELATION_LIMIT + 10 {
        let (foreground, background, task) = (
            format!("fg_{index}"),
            format!("bg_{index}"),
            format!("bash_{index}"),
        );
        lines.extend([
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": foreground, "name": "Bash", "input": {"command": "echo"}},
                {"type": "tool_use", "id": background, "name": "Bash", "input": {"command": "sleep 1", "run_in_background": true}},
            ]}}),
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": foreground, "content": "ok"},
                {"type": "tool_result", "tool_use_id": background, "content": "iniciado"},
            ]}}),
            json!({"type": "system", "subtype": "task_started", "task_id": task, "tool_use_id": background, "task_type": "local_bash"}),
            json!({"type": "system", "subtype": "task_updated", "task_id": task, "patch": {"status": "completed"}}),
            json!({"type": "system", "subtype": "task_notification", "task_id": task, "tool_use_id": background, "status": "completed", "duration_ms": 7}),
        ]);
    }
    lines.extend([
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "call_agent", "name": "Agent", "input": {}}]}}),
        json!({"type": "system", "subtype": "task_started", "task_id": "hijo", "tool_use_id": "call_agent", "task_type": "local_agent"}),
        json!({"type": "assistant", "agent_id": "hijo", "parent_tool_use_id": "call_agent", "message": {"content": [{"type": "tool_use", "id": "call_nieto", "name": "Agent", "input": {}}]}}),
        json!({"type": "system", "subtype": "task_started", "task_id": "nieto", "tool_use_id": "call_nieto", "task_type": "local_agent"}),
        json!({"type": "assistant", "agent_id": "nieto", "parent_tool_use_id": "call_nieto", "message": {"content": [{"type": "text", "text": "Hecho."}]}}),
    ]);
    let events: Vec<_> = lines
        .iter()
        .enumerate()
        .flat_map(|(offset, line)| {
            Adapter
                .normalize(
                    &contract::record("stdout", offset as u64, &line.to_string()),
                    &mut context,
                )
                .unwrap()
        })
        .map(|item| item.event)
        .collect();
    let ended: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.body {
            EventBody::ConsoleEnded(ended) => Some(ended.duration_ms),
            _ => None,
        })
        .collect();
    assert_eq!(ended.len(), CORRELATION_LIMIT + 10);
    assert!(ended.iter().all(|duration| *duration == Some(7)));
    assert!(context.consoles.is_empty());
    assert!(context.held.is_empty());
    assert!(
        events
            .iter()
            .all(|event| !event.agent_id.starts_with("task:bash_"))
    );
    let reply = events.last().unwrap();
    assert_eq!(reply.agent_id, "task:nieto");
    assert_eq!(reply.parent_agent_id.as_deref(), Some("task:hijo"));
}
