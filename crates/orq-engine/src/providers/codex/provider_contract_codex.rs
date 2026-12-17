use std::path::{Path, PathBuf};

use orq_core::config::Integration;
use orq_core::event::TEXT_LIMIT;
use serde_json::{Value, json};

use super::{Adapter, parse_rate_limits};
use crate::providers::contract::{self, FakeIo, LAUNCH_ID, output, provider_contract};
use crate::providers::{
    AdapterError, CatalogModel, LaunchRequest, LaunchSpec, NativeSpec, ObservedRun, ProbeRequest,
    ProcessSpec, ProviderAdapter, SessionMetadata, SessionRequest, TranscriptLocation,
    TranscriptSource, WorkerExit, WorkerOutcome,
};

provider_contract!(Adapter);

const EXEC: &str = include_str!("fixtures/exec.stream.jsonl");
const ROLLOUT: &str = include_str!("fixtures/rollout.jsonl");
const THREAD: &str = "33333333-3333-4333-8333-333333333333";
const SERVER: [&str; 1] = ["app-server"];
const INITIALIZED: &str = r#"{"id":1,"result":{"userAgent":"codex"}}"#;
const INITIALIZE: &str = r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"orquestador-quota","version":"1.0.0"}}}
{"method":"initialized","params":{}}
"#;
const CODEX: &str = r#"{"ordinaryUsageAllowed":true,"rateLimits":{"limitId":"codex","primary":{"usedPercent":64,"windowDurationMins":300,"resetsAt":1793905712}},"rateLimitsByLimitId":{"codex":{"limitId":"codex","rateLimitReachedType":null,"primary":{"usedPercent":64,"windowDurationMins":300,"resetsAt":1793905712},"secondary":{"usedPercent":19,"windowDurationMins":10080,"resetsAt":1794322515}},"codex-sol":{"limitId":"codex-sol","rateLimitReachedType":null,"primary":{"usedPercent":92,"windowDurationMins":1440,"resetsAt":1794000000}}}}"#;
const UNKNOWN: &str = "rateLimits null: cuota desconocida, no libre";
const BLOCKED: &str = "ordinaryUsageAllowed=false: uso ordinario bloqueado";
const CREDITS: &str =
    "hay créditos de reinicio de límites: no los consumas sin autorización del usuario";

fn cli() -> Integration {
    contract::integration_config("codex-cli", "codex")
}

fn response(id: u64, result: &str) -> String {
    format!(r#"{{"id":{id},"result":{result}}}"#)
}

fn server(lines: &[&str]) -> FakeIo {
    FakeIo::default().session("codex", &SERVER, lines)
}

fn launch() -> String {
    format!("launch:{LAUNCH_ID}")
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn probe_reports_version_failure_and_missing_executable() {
    let version = |result| FakeIo::default().command("codex", &["--version"], result);
    for (fake, expected) in [
        (
            version(Ok(output(0, "codex-cli 0.173.0\n", ""))),
            json!({"ok": true, "version": "codex-cli 0.173.0", "detalle": null}),
        ),
        (
            version(Ok(output(2, "", " sin acceso \n"))),
            json!({"ok": false, "version": null, "detalle": "sin acceso"}),
        ),
        (
            FakeIo::default(),
            json!({"ok": false, "detalle": "no se encuentra 'codex' en PATH"}),
        ),
    ] {
        contract::assert_probe(&Adapter, &cli(), &ProbeRequest::default(), &fake, expected);
    }
}

#[test]
fn launch_execs_json_with_effort_sandbox_and_directories_but_never_the_report() {
    let fake = FakeIo::default();
    let brief = "Implementa la pista.\nCon acentos: áéíóú.";
    let assert_args = |request: &LaunchRequest, tail: &[&str]| {
        let expected = ProcessSpec {
            args: ["exec", "--json", "-m", "modelo-1"]
                .iter()
                .chain(tail)
                .map(|arg| arg.to_string())
                .collect(),
            ..contract::process_spec("codex")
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
    let text = |path: &Path| path.to_str().unwrap().to_owned();
    let project = text(&write.project);
    let scratch = text(write.scratch.as_ref().unwrap());
    let extra = [
        std::env::temp_dir().join("orq-contract").join("extra uno"),
        std::env::temp_dir().join("orq-contract").join("extra-dos"),
    ];
    let [first, second] = extra.each_ref().map(|dir| text(dir));
    let effort = ["-c", "model_reasoning_effort=high"];
    assert_args(
        &write,
        &[
            effort[0],
            effort[1],
            "-s",
            "workspace-write",
            "--skip-git-repo-check",
            "-C",
            &project,
            "--add-dir",
            &scratch,
            "-",
        ],
    );
    assert_args(
        &contract::launch_request(true),
        &[
            effort[0],
            effort[1],
            "-s",
            "read-only",
            "--skip-git-repo-check",
            "-C",
            &project,
            "-",
        ],
    );
    let unsandboxed = LaunchRequest {
        unsandboxed_authorized: true,
        extra_dirs: extra.to_vec(),
        ..write.clone()
    };
    assert_args(
        &unsandboxed,
        &[
            effort[0],
            effort[1],
            "--dangerously-bypass-approvals-and-sandbox",
            "--skip-git-repo-check",
            "-C",
            &project,
            "--add-dir",
            &scratch,
            "--add-dir",
            &first,
            "--add-dir",
            &second,
            "-",
        ],
    );
    let review = LaunchRequest {
        effort: Some(String::new()),
        unsandboxed_authorized: true,
        extra_dirs: extra.to_vec(),
        ..contract::launch_request(true)
    };
    assert_args(
        &review,
        &[
            "-s",
            "read-only",
            "--skip-git-repo-check",
            "-C",
            &project,
            "-",
        ],
    );
    let without_report = LaunchRequest {
        effort: None,
        scratch: None,
        report: None,
        ..write.clone()
    };
    assert_args(
        &without_report,
        &[
            "-s",
            "workspace-write",
            "--skip-git-repo-check",
            "-C",
            &project,
            "-",
        ],
    );
    let repo_dir = tempfile::tempdir().unwrap();
    let nested = repo_dir.path().join("packages").join("app");
    std::fs::create_dir_all(repo_dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(&nested).unwrap();
    let in_repo = LaunchRequest {
        effort: None,
        scratch: None,
        project: nested.clone(),
        ..write.clone()
    };
    let nested_text = text(&nested);
    assert_args(
        &in_repo,
        &["-s", "workspace-write", "-C", &nested_text, "-"],
    );
    let mut undeclared = cli();
    undeclared.ejecutable = None;
    assert_eq!(
        Adapter.command(&undeclared, &write, &fake.io()),
        Err(AdapterError::InvalidRequest(
            "la integración codex-cli no declara 'ejecutable'".into()
        ))
    );
    let native = LaunchSpec::Native(NativeSpec {
        tool: "Agent".into(),
        model: "modelo-1".into(),
        effort: None,
        note: String::new(),
    });
    assert_eq!(
        Adapter.input(&native, brief),
        Err(AdapterError::Unsupported)
    );
    assert!(fake.commands_run().is_empty() && fake.sessions_spawned().is_empty());
}

#[test]
fn quota_reads_every_limit_window_over_the_app_server() {
    let fake = server(&[
        "no es json",
        r#"{"method":"account/updated","params":{}}"#,
        "[]",
        INITIALIZED,
        &response(9, "{}"),
        &response(2, CODEX),
    ]);
    let snapshot = Adapter.quota(&cli(), &fake.io()).unwrap().unwrap();
    let expected = json!({
        "proveedor": "codex",
        "fuente": "codex-app-server",
        "hora": "2026-12-02T18:00:00+00:00",
        "medidores": [
            {"id": "codex:primary", "limit_id": "codex", "nombre": null, "duracion_min": 300, "consumido_pct": 64, "restante_pct": 36, "reset": "2026-11-05T19:08:32+00:00", "bloqueado": false},
            {"id": "codex:secondary", "limit_id": "codex", "nombre": null, "duracion_min": 10080, "consumido_pct": 19, "restante_pct": 81, "reset": "2026-11-10T14:55:15+00:00", "bloqueado": false},
            {"id": "codex-sol:primary", "limit_id": "codex-sol", "nombre": null, "duracion_min": 1440, "consumido_pct": 92, "restante_pct": 8, "reset": "2026-11-06T21:20:00+00:00", "bloqueado": false}
        ],
        "avisos": []
    });
    assert_eq!(
        serde_json::to_string(&snapshot).unwrap(),
        expected.to_string()
    );
    assert_eq!(
        fake.session_input(),
        format!("{INITIALIZE}{{\"id\":2,\"method\":\"account/rateLimits/read\"}}\n")
    );
    assert_eq!(
        fake.sessions_spawned(),
        [SessionRequest {
            executable: "codex".into(),
            args: vec!["app-server".into()],
            stdin: true,
            merge_stderr: false,
        }]
    );
    contract::assert_quota(&Adapter, &cli(), &fake, Ok(Some(snapshot)));
}

#[test]
fn quota_parser_keeps_python_fallbacks_blocks_and_warnings() {
    let parse = |result: Value| parse_rate_limits(&result, "hora".into());
    for empty in [
        json!({"rateLimits": null}),
        json!({}),
        json!(null),
        json!({"rateLimitsByLimitId": {}, "rateLimits": {}}),
    ] {
        let snapshot = parse(empty);
        assert!(snapshot.meters.is_empty());
        assert_eq!(snapshot.warnings, [UNKNOWN]);
    }
    let mut codex: Value = serde_json::from_str(CODEX).unwrap();
    codex["ordinaryUsageAllowed"] = json!(false);
    let blocked = parse(codex);
    assert_eq!(blocked.meters.len(), 3);
    assert!(
        blocked
            .meters
            .iter()
            .all(|meter| meter["bloqueado"] == true)
    );
    assert_eq!(blocked.warnings, [BLOCKED]);

    let meter = |id: &str,
                 limit: &str,
                 used: Value,
                 remaining: Value,
                 reset: Value,
                 blocked: bool| json!({"id": id, "limit_id": limit, "nombre": null, "duracion_min": null, "consumido_pct": used, "restante_pct": remaining, "reset": reset, "bloqueado": blocked});
    let fallback = parse(json!({
        "rateLimits": {"limitId": "", "limitName": "Plus", "primary": {"usedPercent": 19.5, "windowDurationMins": 300, "resetsAt": 1793905712.5}, "secondary": {"usedPercent": "50"}},
        "rateLimitResetCredits": 2
    }));
    assert_eq!(
        serde_json::to_value(&fallback.meters).unwrap(),
        json!([{"id": "codex:primary", "limit_id": "codex", "nombre": "Plus", "duracion_min": 300, "consumido_pct": 19.5, "restante_pct": 80.5, "reset": "2026-11-05T19:08:32.500000+00:00", "bloqueado": false}])
    );
    assert_eq!(fallback.warnings, [CREDITS]);

    let edges = parse(json!({
        "rateLimitsByLimitId": {
            "alcanzado": {"rateLimitReachedType": "primary", "primary": {"usedPercent": 10, "resetsAt": "mañana"}},
            "lleno": {"rateLimitReachedType": null, "primary": {"usedPercent": 100}, "secondary": {"usedPercent": 150.0, "resetsAt": null}},
            "roto": "x",
            "sin_ventanas": {"primary": null}
        },
        "rateLimits": {"limitId": "ignorado", "primary": {"usedPercent": 1}},
        "ordinaryUsageAllowed": null,
        "rateLimitResetCredits": 0
    }));
    assert_eq!(
        serde_json::to_value(&edges.meters).unwrap(),
        json!([
            meter(
                "alcanzado:primary",
                "alcanzado",
                json!(10),
                json!(90),
                Value::Null,
                true
            ),
            meter(
                "lleno:primary",
                "lleno",
                json!(100),
                json!(0),
                Value::Null,
                true
            ),
            meter(
                "lleno:secondary",
                "lleno",
                json!(150.0),
                json!(0),
                Value::Null,
                true
            ),
        ])
    );
    assert!(edges.warnings.is_empty());
    assert_eq!(
        parse(json!({"ordinaryUsageAllowed": false, "rateLimitResetCredits": {"x": 1}})).warnings,
        [UNKNOWN, BLOCKED, CREDITS]
    );
    for result in [r#"{"rateLimits":null}"#, "null"] {
        let fake = server(&[INITIALIZED, &response(2, result)]);
        contract::assert_unknown_quota(&Adapter, &cli(), &fake);
    }
}

#[test]
fn quota_deadline_is_unknown_and_other_rpc_failures_are_errors() {
    for (lines, method) in [
        (&[][..], "initialize"),
        (&[INITIALIZED], "account/rateLimits/read"),
    ] {
        let stalled = FakeIo::default().stalled_session("codex", &SERVER, lines);
        contract::assert_unknown_quota(&Adapter, &cli(), &stalled);
        assert_eq!(
            Adapter
                .quota(&cli(), &stalled.io())
                .unwrap()
                .unwrap()
                .warnings,
            [format!(
                "app-server sin respuesta a {method}: cuota desconocida, no libre"
            )]
        );
    }
    let failure = r#"{"id":2,"error":{"code":-32600,"message":"no autenticado"}}"#;
    let mut undeclared = cli();
    undeclared.ejecutable = None;
    for (integration, fake, error) in [
        (
            cli(),
            server(&[INITIALIZED]),
            AdapterError::Unavailable("app-server terminó antes de responder".into()),
        ),
        (
            cli(),
            server(&[
                INITIALIZED,
                r#"{"id":2,"method":"item/tool/requestUserInput"}"#,
            ]),
            AdapterError::Unavailable("app-server terminó antes de responder".into()),
        ),
        (
            cli(),
            server(&[INITIALIZED, failure]),
            AdapterError::Protocol(
                r#"account/rateLimits/read: {"code":-32600,"message":"no autenticado"}"#.into(),
            ),
        ),
        (
            cli(),
            server(&[r#"{"id":1,"error":null}"#]),
            AdapterError::Protocol("initialize: null".into()),
        ),
        (
            cli(),
            server(&[INITIALIZED, r#"{"id":2}"#]),
            AdapterError::Protocol(
                "account/rateLimits/read: respuesta sin 'result' ni 'error'".into(),
            ),
        ),
        (
            cli(),
            FakeIo::default(),
            AdapterError::Unavailable("no se encuentra 'codex' en PATH".into()),
        ),
        (
            undeclared,
            server(&[]),
            AdapterError::InvalidRequest("la integración codex-cli no declara 'ejecutable'".into()),
        ),
    ] {
        contract::assert_quota(&Adapter, &integration, &fake, Err(error));
    }
}

#[test]
fn catalog_pages_model_list_until_the_cursor_ends() {
    let first = response(
        2,
        r#"{"data":[{"id":"gpt-6.1-sol","model":"gpt-6.1-sol","displayName":"GPT-6.1 Sol","supportedReasoningEfforts":[{"reasoningEffort":"low","description":"x"},{"reasoningEffort":"high"}],"isDefault":true},{"id":"","model":"gpt-6-luna","displayName":"GPT-6 Luna","supportedReasoningEfforts":["medium",7],"isDefault":false},{"displayName":"sin id"}],"nextCursor":"c2"}"#,
    );
    let second = response(
        3,
        r#"{"data":[{"id":"gpt-6.2-sol","supportedReasoningEfforts":[{"description":"sin esfuerzo"}]}],"nextCursor":null}"#,
    );
    let fake = server(&[INITIALIZED, &first, &second]);
    let model = |id: &str, name: &str, efforts: &[&str], is_default| CatalogModel {
        id: id.into(),
        name: name.into(),
        efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
        is_default,
        default_effort: None,
    };
    let expected = vec![
        model("gpt-6.1-sol", "GPT-6.1 Sol", &["low", "high"], Some(true)),
        model("gpt-6-luna", "GPT-6 Luna", &["medium"], Some(false)),
        model("gpt-6.2-sol", "gpt-6.2-sol", &[], None),
    ];
    let catalog = Adapter.catalog(&cli(), &fake.io()).unwrap().unwrap();
    assert_eq!(catalog, expected);
    assert_eq!(
        serde_json::to_value(&catalog).unwrap()[0],
        json!({"id": "gpt-6.1-sol", "nombre": "GPT-6.1 Sol", "esfuerzos": ["low", "high"], "predeterminado": true})
    );
    assert_eq!(
        fake.session_input(),
        format!(
            "{INITIALIZE}{}\n{}\n",
            r#"{"id":2,"method":"model/list","params":{"limit":50,"includeHidden":false}}"#,
            r#"{"id":3,"method":"model/list","params":{"limit":50,"includeHidden":false,"cursor":"c2"}}"#
        )
    );
    contract::assert_catalog(&Adapter, &cli(), &fake, Ok(Some(expected)));
}

#[test]
fn catalog_stops_after_twenty_pages_and_deadlines_are_typed_errors() {
    let pages: Vec<String> = (2..=22)
        .map(|id| {
            response(
                id,
                &format!(r#"{{"data":[{{"id":"m{id}"}}],"nextCursor":"c{id}"}}"#),
            )
        })
        .collect();
    let lines: Vec<&str> = [INITIALIZED]
        .into_iter()
        .chain(pages.iter().map(String::as_str))
        .collect();
    let fake = server(&lines);
    let catalog = Adapter.catalog(&cli(), &fake.io()).unwrap().unwrap();
    assert_eq!(catalog.len(), 20);
    assert_eq!(catalog.last().unwrap().id, "m21");
    assert_eq!(fake.session_input().matches("model/list").count(), 20);
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &FakeIo::default().stalled_session("codex", &SERVER, &[INITIALIZED]),
        Err(AdapterError::Timeout(
            "app-server sin respuesta a model/list".into(),
        )),
    );
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &server(&[INITIALIZED, r#"{"id":2}"#]),
        Err(AdapterError::Protocol(
            "model/list: respuesta sin 'result' ni 'error'".into(),
        )),
    );
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &FakeIo::default(),
        Err(AdapterError::Unavailable(
            "no se encuentra 'codex' en PATH".into(),
        )),
    );
}

#[test]
fn metadata_records_the_first_verified_thread_from_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "codex-cli");
    write(
        &run.stdout,
        &format!(
            "texto\n{{\"type\":\"thread.started\",\"thread_id\":\"no-uuid\"}}\n{EXEC}{{\"type\":\"thread.started\",\"thread_id\":\"44444444-4444-4444-8444-444444444444\"}}\n"
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &FakeIo::default(),
        Ok(Some(SessionMetadata(
            json!({
                "sesion": THREAD,
                "tokens": {"entrada": 1200, "salida": 40, "cache_leida": 0, "total": 1240}
            })
            .as_object()
            .unwrap()
            .clone(),
        ))),
    );
    write(
        &run.stdout,
        &format!(
            "{EXEC}{{\"type\":\"error\",\"message\":\"Reconnecting... 1/5\"}}\n{{\"type\":\"turn.failed\",\"error\":{{\"message\":\"You've hit your usage limit. Try again at 10:35 PM.\"}}}}\n"
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &FakeIo::default(),
        Ok(Some(SessionMetadata(
            json!({
                "sesion": THREAD,
                "tokens": {"entrada": 1200, "salida": 40, "cache_leida": 0, "total": 1240},
                "error": "You've hit your usage limit. Try again at 10:35 PM."
            })
            .as_object()
            .unwrap()
            .clone(),
        ))),
    );
    write(
        &run.stdout,
        concat!(
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1000,\"cached_input_tokens\":400,\"output_tokens\":50,\"reasoning_output_tokens\":10}}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":500,\"cached_input_tokens\":200,\"output_tokens\":30,\"reasoning_output_tokens\":5}}\n",
        ),
    );
    let summed = Adapter
        .metadata(&run, &FakeIo::default().io())
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_string(&summed.0["tokens"]).unwrap(),
        r#"{"entrada":900,"salida":80,"pensamiento":15,"cache_leida":600,"total":980}"#
    );
    write(
        &run.stdout,
        "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":1018741,\"cached_input_tokens\":919854,\"cache_write_input_tokens\":0,\"output_tokens\":6260,\"reasoning_output_tokens\":2025}}\n",
    );
    let rev = Adapter
        .metadata(&run, &FakeIo::default().io())
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_string(&rev.0["tokens"]).unwrap(),
        r#"{"entrada":98887,"salida":6260,"pensamiento":2025,"cache_leida":919854,"total":105147}"#
    );
    write(
        &run.stdout,
        concat!(
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":\"100\",\"cached_input_tokens\":-1,\"output_tokens\":null,\"reasoning_output_tokens\":false}}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"cached_input_tokens\":50}}\n",
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &FakeIo::default(),
        Ok(Some(SessionMetadata(
            json!({"tokens": {"cache_leida": 50}})
                .as_object()
                .unwrap()
                .clone(),
        ))),
    );
    write(
        &run.stdout,
        "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":\"100\",\"cached_input_tokens\":-1,\"output_tokens\":null}}\n",
    );
    contract::assert_metadata(&Adapter, &run, &FakeIo::default(), Ok(None));
    write(
        &run.stdout,
        "{\"type\":\"error\",\"message\":\"429 Too Many Requests; retrying\"}\n{\"type\":\"turn.completed\"}\n",
    );
    contract::assert_metadata(&Adapter, &run, &FakeIo::default(), Ok(None));
    write(&run.stdout, "{\"type\":\"turn.started\"}\n");
    contract::assert_metadata(&Adapter, &run, &FakeIo::default(), Ok(None));
    std::fs::remove_file(&run.stdout).unwrap();
    assert!(matches!(
        Adapter.metadata(&run, &FakeIo::default().io()),
        Err(AdapterError::Unavailable(_))
    ));
}

#[test]
fn final_report_is_the_last_agent_message_and_only_quota_errors_are_reclassified() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "codex-cli");
    write(&run.stdout, EXEC);
    contract::assert_final_report(
        &Adapter,
        &run,
        &FakeIo::default(),
        Ok(Some("Lectura terminada.".into())),
    );
    write(
        &run.stdout,
        "{\"type\":\"item.updated\",\"item\":{\"id\":\"a\",\"type\":\"agent_message\",\"text\":\"parcial\"}}\n{\"type\":\"item.completed\",\"item\":{\"id\":\"b\",\"type\":\"agent_message\",\"text\":\"  \"}}\n",
    );
    contract::assert_final_report(&Adapter, &run, &FakeIo::default(), Ok(None));
    let outcome = |state| WorkerOutcome { state, cause: None };
    let error =
        |message: &str| SessionMetadata(json!({"error": message}).as_object().unwrap().clone());
    let quota = Some(WorkerOutcome {
        state: WorkerExit::Fallido,
        cause: Some("cuota".into()),
    });
    for state in [WorkerExit::Terminado, WorkerExit::Fallido] {
        contract::assert_classification(&Adapter, &outcome(state), None, Some("informe"), None);
        for message in [
            "You've hit your usage limit. Try again at 10:35 PM.",
            "usage_limit_exceeded",
        ] {
            contract::assert_classification(
                &Adapter,
                &outcome(state),
                Some(&error(message)),
                None,
                quota.clone(),
            );
        }
        contract::assert_classification(
            &Adapter,
            &outcome(state),
            Some(&error("stream disconnected")),
            None,
            None,
        );
    }
    for state in [WorkerExit::Timeout, WorkerExit::Cancelado] {
        contract::assert_classification(
            &Adapter,
            &outcome(state),
            Some(&error("usage_limit_exceeded")),
            None,
            None,
        );
    }
}

fn rollout_path(home: &Path, day: &str, thread: &str) -> PathBuf {
    home.join(".codex")
        .join("sessions")
        .join("2026")
        .join(&day[..2])
        .join(&day[3..])
        .join(format!("rollout-2026-{day}T10-00-00-{thread}.jsonl"))
}

fn session_run(dir: &Path, session: Option<&str>) -> ObservedRun {
    ObservedRun {
        session_id: session.map(str::to_owned),
        ..contract::observed_run(dir, "codex-cli")
    }
}

#[test]
fn transcript_sources_verify_the_rollout_thread_near_the_launch_date() {
    let stdout = |run: &ObservedRun| TranscriptSource {
        identity: "stdout".into(),
        priority: 0,
        location: TranscriptLocation::OwnedLog(run.stdout.clone()),
    };
    let found = |run: &ObservedRun, path: &Path| {
        vec![
            stdout(run),
            TranscriptSource {
                identity: "rollout".into(),
                priority: 1,
                location: TranscriptLocation::ExternalJsonl(path.to_path_buf()),
            },
        ]
    };
    let other = ROLLOUT.replacen(THREAD, "44444444-4444-4444-8444-444444444444", 1);
    for (rollouts, located) in [
        (&[("12-01", ROLLOUT)][..], Some("12-01")),
        (&[("12-03", ROLLOUT)], Some("12-03")),
        (&[("12-02", "")], None),
        (&[("12-02", other.as_str())], None),
        (&[("11-29", ROLLOUT)], None),
        (&[("12-01", ROLLOUT), ("12-02", ROLLOUT)], None),
        (
            &[("12-02", ROLLOUT), ("12-02", other.as_str())],
            Some("12-02"),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        for (index, (day, text)) in rollouts.iter().enumerate() {
            let path = rollout_path(dir.path(), day, THREAD);
            let path = if index == 0 {
                path
            } else {
                path.with_file_name(format!("rollout-2026-{day}T11-00-00-{THREAD}.jsonl"))
            };
            write(&path, text);
        }
        let home = FakeIo::default().home(dir.path());
        for session in [THREAD.to_owned(), THREAD.to_uppercase()] {
            let run = session_run(dir.path(), Some(&session));
            let expected = located.map_or_else(
                || vec![stdout(&run)],
                |day| found(&run, &rollout_path(dir.path(), day, THREAD)),
            );
            contract::assert_transcript_sources(&Adapter, &run, &home, &expected);
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let path = rollout_path(dir.path(), "12-02", THREAD);
    write(&path, ROLLOUT);
    let configured = FakeIo::default()
        .var("CODEX_HOME", dir.path().join(".codex").to_str().unwrap())
        .home(&dir.path().join("otro"));
    let run = session_run(dir.path(), Some(THREAD));
    contract::assert_transcript_sources(&Adapter, &run, &configured, &found(&run, &path));
    let home = FakeIo::default().home(dir.path());
    let relative = FakeIo::default()
        .var("CODEX_HOME", "relativo")
        .home(dir.path());
    for (session, fake) in [
        (None, &home),
        (Some("../../secreto"), &home),
        (Some("*"), &home),
        (Some(THREAD), &relative),
        (Some(THREAD), &FakeIo::default()),
    ] {
        let run = session_run(dir.path(), session);
        contract::assert_transcript_sources(&Adapter, &run, fake, &[stdout(&run)]);
    }
}

fn event(id: &str, kind: &str, content: Value) -> Value {
    json!({"id": id, "agentId": launch(), "parentAgentId": "root", "role": "implementation", "model": "modelo-1", "effort": "high", "kind": kind, "content": content})
}

fn thread_key(native: &str) -> String {
    format!("{THREAD}:{native}")
}

#[test]
fn normalize_exec_json_stdout() {
    let read = json!({
        "callId": "item_1", "name": "command_execution", "inputSummary": "cat src/main.rs",
        "console": {"command": "cat src/main.rs", "description": null, "background": false},
    });
    let turn_end = EXEC.find(r#"{"type":"turn.completed""#).unwrap();
    contract::assert_normalized(
        &Adapter,
        &contract::records("stdout", EXEC),
        &[
            json!({"id": thread_key("thread.started"), "timestampSource": "received", "kind": "status", "content": {"state": "running", "detail": null}}),
            event(&thread_key("item_1"), "tool_use", read.clone()),
            event(&thread_key("item_1"), "tool_use", read),
            event(
                &thread_key("item_1:result"),
                "tool_result",
                json!({"callId": "item_1", "output": "fn main() {}\n", "isError": false}),
            ),
            event(
                &thread_key("item_2"),
                "message",
                json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
            ),
            event(
                &format!("stdout:{turn_end}"),
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": null, "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_rollout_skips_duplicate_projections() {
    contract::assert_normalized(
        &Adapter,
        &contract::records("rollout", ROLLOUT),
        &[
            json!({"id": thread_key("1"), "agentId": launch(), "timestamp": "2026-01-02T10:00:01Z", "timestampSource": "provider", "kind": "status", "content": {"state": "running", "detail": null}}),
            event(
                &thread_key("3"),
                "message",
                json!({"speaker": "user", "text": "Lee src/main.rs", "provisional": false}),
            ),
            event(
                &thread_key("4"),
                "tool_use",
                json!({"callId": "call_demo_codex", "name": "read_file", "inputSummary": "src/main.rs", "console": null}),
            ),
            event(
                &thread_key("5"),
                "tool_result",
                json!({"callId": "call_demo_codex", "output": "fn main() {}", "isError": false}),
            ),
            event(
                &thread_key("6"),
                "message",
                json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
            ),
            json!({"id": thread_key("8"), "timestamp": "2026-01-02T10:00:07Z", "kind": "result", "content": {"scope": "turn", "outcome": "succeeded", "summary": "Lectura terminada.", "exitCode": null}}),
        ],
    );
}

#[test]
fn normalize_tool_items_failures_and_unknown_events() {
    let lines = [
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"Sin hilo"}}"#.to_string(),
        r#"{"type":"thread.started","thread_id":"no-uuid"}"#.into(),
        format!(r#"{{"type":"thread.started","thread_id":"{THREAD}"}}"#),
        r#"{"type":"item.updated","item":{"id":"item_1","type":"agent_message","text":"Borrador"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_2","type":"mcp_tool_call","server":"docs","tool":"buscar","arguments":{"consulta":"cuota"},"result":null,"error":{"message":"sin conexión"},"status":"failed"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_3","type":"mcp_tool_call","server":"docs","tool":"leer","arguments":{"a":1,"b":2},"result":{"content":[{"type":"text","text":"uno"},{"type":"image"},{"type":"text","text":"dos"}]},"error":null,"status":"completed"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_4","type":"command_execution","command":"cargo test","aggregated_output":"error","exit_code":1,"status":"failed"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_5","type":"command_execution","command":"rm -rf x","aggregated_output":"","exit_code":null,"status":"declined"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_6","type":"file_change","changes":[{"path":"src/a.rs","kind":"update"},{"path":"src/b.rs","kind":"add"}],"status":"completed"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_7","type":"web_search","query":"codex exec"}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_8","type":"todo_list","items":[{"text":"a","completed":false}]}}"#.into(),
        r#"{"type":"item.completed","item":{"id":"item_9","type":"error","message":"Reconectando 1/5"}}"#.into(),
        r#"{"type":"error","message":"stream desconectado"}"#.into(),
        r#"{"type":"turn.failed","error":{"message":"límite de uso alcanzado"}}"#.into(),
        r#"{"type":"response_item","ordinal":14,"payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"permisos"}]}}"#.into(),
        r#"{"type":"response_item","ordinal":15,"payload":{"type":"custom_tool_call","call_id":"call_patch","name":"apply_patch","input":"*** Begin Patch"}}"#.into(),
        r#"{"type":"response_item","ordinal":16,"payload":{"type":"custom_tool_call_output","call_id":"call_patch","output":[{"type":"input_text","text":"Hecho"}]}}"#.into(),
        r#"{"type":"response_item","ordinal":17,"payload":{"type":"function_call","name":"shell","arguments":"{}"}}"#.into(),
        r#"{"type":"response_item","payload":{"type":"function_call","call_id":"call_ls","name":"shell","arguments":"ls -la"}}"#.into(),
        r#"{"type":"response_item","ordinal":19,"payload":{"type":"reasoning","summary":[]}}"#.into(),
        r#"{"type":"event_msg","ordinal":20,"payload":{"type":"agent_message","message":"Duplicado"}}"#.into(),
        r#"{"type":"event_msg","ordinal":21,"payload":{"type":"turn_aborted","reason":"interrupted"}}"#.into(),
        r#"{"type":"turn_context","ordinal":22,"payload":{"model":"otro"}}"#.into(),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("stdout", offset as u64, line))
        .collect();
    let tool = |id: &str, name: &str, input: &str| {
        let console = (name == "command_execution")
            .then(|| json!({"command": input, "description": null, "background": false}));
        json!({"callId": id, "name": name, "inputSummary": input, "console": console})
    };
    let output = |id: &str, output: &str, error: bool| json!({"callId": id, "output": output, "isError": error});
    let said = |speaker: &str, text: &str, provisional: bool| json!({"speaker": speaker, "text": text, "provisional": provisional});
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            event("stdout:0", "message", said("assistant", "Sin hilo", false)),
            json!({"id": "stdout:1", "kind": "status"}),
            json!({"id": thread_key("thread.started"), "kind": "status"}),
            event(
                &thread_key("item_1"),
                "message",
                said("assistant", "Borrador", true),
            ),
            event(
                &thread_key("item_2"),
                "tool_use",
                tool("item_2", "docs.buscar", "cuota"),
            ),
            event(
                &thread_key("item_2:result"),
                "tool_result",
                output("item_2", "sin conexión", true),
            ),
            event(
                &thread_key("item_3"),
                "tool_use",
                tool("item_3", "docs.leer", r#"{"a":1,"b":2}"#),
            ),
            event(
                &thread_key("item_3:result"),
                "tool_result",
                output("item_3", "uno\ndos", false),
            ),
            event(
                &thread_key("item_4"),
                "tool_use",
                tool("item_4", "command_execution", "cargo test"),
            ),
            event(
                &thread_key("item_4:result"),
                "tool_result",
                output("item_4", "error", true),
            ),
            event(
                &thread_key("item_5"),
                "tool_use",
                tool("item_5", "command_execution", "rm -rf x"),
            ),
            event(
                &thread_key("item_5:result"),
                "tool_result",
                output("item_5", "", true),
            ),
            event(
                &thread_key("item_6"),
                "tool_use",
                tool("item_6", "file_change", "update src/a.rs\nadd src/b.rs"),
            ),
            event(
                &thread_key("item_6:result"),
                "tool_result",
                output("item_6", "", false),
            ),
            event(
                &thread_key("item_7"),
                "tool_use",
                tool("item_7", "web_search", "codex exec"),
            ),
            event(
                &thread_key("item_7:result"),
                "tool_result",
                output("item_7", "", false),
            ),
            event(
                &thread_key("item_9"),
                "message",
                said("system", "Reconectando 1/5", false),
            ),
            event(
                "stdout:12",
                "message",
                said("system", "stream desconectado", false),
            ),
            event(
                "stdout:13",
                "result",
                json!({"scope": "turn", "outcome": "failed", "summary": "límite de uso alcanzado", "exitCode": null}),
            ),
            event(
                &thread_key("15"),
                "tool_use",
                tool("call_patch", "apply_patch", "*** Begin Patch"),
            ),
            event(
                &thread_key("16"),
                "tool_result",
                output("call_patch", "Hecho", false),
            ),
            event("stdout:18", "tool_use", tool("call_ls", "shell", "ls -la")),
            event(
                &thread_key("21"),
                "result",
                json!({"scope": "turn", "outcome": "canceled", "summary": "interrupted", "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_bounds_texts_and_secrets() {
    let secret = format!("clave sk-{}", "B".repeat(20));
    let long = format!("{} {secret}", "x".repeat(TEXT_LIMIT));
    let lines = [
        json!({"type": "thread.started", "thread_id": THREAD}),
        json!({"type": "item.completed", "item": {"id": "item_0", "type": "agent_message", "text": long}}),
        json!({"type": "item.completed", "item": {"id": "item_1", "type": "command_execution", "command": "y".repeat(5000), "aggregated_output": secret, "exit_code": 0, "status": "completed"}}),
        json!({"type": "turn.failed", "error": {"message": long}}),
        json!({"type": "response_item", "ordinal": 4, "payload": {"type": "function_call_output", "call_id": "call_1", "output": long}}),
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
            json!({"kind": "status"}),
            json!({"kind": "message"}),
            json!({"kind": "tool_use"}),
            json!({"kind": "tool_result", "content": {"callId": "item_1", "output": "clave [redactado]", "isError": false}}),
            json!({"kind": "result"}),
            json!({"kind": "tool_result"}),
        ],
    );
}
