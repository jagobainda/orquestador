use std::path::{Path, PathBuf};
use std::time::Duration;

use orq_core::config::Integration;
use orq_core::event::TEXT_LIMIT;
use serde_json::{Value, json};

use super::{Adapter, MODELS_PATH, REVIEWER, USAGE_PATH, WORKER, models, usage, web};
use crate::providers::contract::{self, FakeIo, LAUNCH_ID, output, provider_contract};
use crate::providers::{
    AdapterError, CatalogModel, HttpRequest, LaunchRequest, LaunchSpec, NativeSpec, ObservedRun,
    ProbeRequest, ProcessSpec, ProviderAdapter, ProviderResource, SessionMetadata, SessionRequest,
    StdinKind, TranscriptLocation, TranscriptSource, WorkerExit, WorkerOutcome,
};

provider_contract!(Adapter);

const STDOUT: &str = include_str!("fixtures/stdout.stream.jsonl");
const WIRE: &str = include_str!("fixtures/wire.jsonl");
const SESSION: &str = "example_55555555-5555-4555-8555-555555555555";
const PORT: u16 = 4242;
const HOUR: &str = "2026-12-02T18:00:00+00:00";
const USAGE: &str = r#"{"code":0,"msg":"ok","data":{"kind":"ok","quota":{"usages":{"limit5h":{"usedRatio":0.2675,"resetAt":"2026-11-05T20:57:19Z"},"monthTotal":{"usedRatio":0.2864,"resetAt":"2026-12-04T00:00:00Z"}},"extraUsage":null}}}"#;

fn cli() -> Integration {
    contract::integration_config("kimi-cli", "kimi")
}

fn web_args() -> [String; 4] {
    ["web", "--no-open", "--port", &PORT.to_string()].map(str::to_owned)
}

fn server(lines: &[&str]) -> FakeIo {
    let args = web_args();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    FakeIo::default().session("kimi", &args, lines)
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn launch() -> String {
    format!("launch:{LAUNCH_ID}")
}

#[test]
fn probe_reports_version_failure_and_missing_executable() {
    let version = |result| FakeIo::default().command("kimi", &["--version"], result);
    for (fake, expected) in [
        (
            version(Ok(output(0, "kimi, version 2.8.1\n", ""))),
            json!({"ok": true, "version": "kimi, version 2.8.1", "detalle": null}),
        ),
        (
            version(Ok(output(1, "", " sin sesión \n"))),
            json!({"ok": false, "version": null, "detalle": "sin sesión"}),
        ),
        (
            FakeIo::default(),
            json!({"ok": false, "detalle": "no se encuentra 'kimi' en PATH"}),
        ),
    ] {
        contract::assert_probe(&Adapter, &cli(), &ProbeRequest::default(), &fake, expected);
    }
}

fn brief_request(read_only: bool) -> LaunchRequest {
    let request = contract::launch_request(read_only);
    LaunchRequest {
        brief_ref: Some(request.scratch.clone().unwrap().join("trabajador.brief.md")),
        extra_dirs: vec![request.project.join("extra")],
        ..request
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

#[test]
fn launch_passes_the_brief_by_file_with_profile_effort_and_directories() {
    let fake = FakeIo::default();
    let brief = "Implementa la pista.\nCon acentos: áéíóú.";
    for (read_only, (file, bytes)) in [(false, WORKER), (true, REVIEWER)] {
        let request = brief_request(read_only);
        let profile = request
            .resources_dir
            .join(env!("CARGO_PKG_VERSION"))
            .join("kimi")
            .join(file);
        let expected = ProcessSpec {
            args: vec![
                "-p".into(),
                format!(
                    "Lee el encargo completo en {} y ejecutalo.",
                    text(request.brief_ref.as_ref().unwrap())
                ),
                "-m".into(),
                "modelo-1".into(),
                "--output-format".into(),
                "stream-json".into(),
                "--agent-file".into(),
                text(&profile),
                "--add-dir".into(),
                text(request.scratch.as_ref().unwrap()),
                "--add-dir".into(),
                text(&request.extra_dirs[0]),
            ],
            env: vec![
                ("KIMI_DISABLE_CRON".into(), "1".into()),
                ("KIMI_MODEL_THINKING_EFFORT".into(), "high".into()),
            ],
            stdin: StdinKind::Empty,
            brief_by_file: true,
            resources: vec![ProviderResource {
                path: profile,
                bytes,
            }],
            ..contract::process_spec("kimi")
        };
        contract::assert_process_launch(&Adapter, &cli(), &request, &fake, brief, &expected, b"");
        assert!(String::from_utf8_lossy(bytes).contains("${base_prompt}"));
    }
    let request = LaunchRequest {
        effort: Some(String::new()),
        scratch: None,
        extra_dirs: Vec::new(),
        unsandboxed_authorized: true,
        ..brief_request(false)
    };
    let Ok(LaunchSpec::Process(spec)) = Adapter.command(&cli(), &request, &fake.io()) else {
        panic!("kimi lanza un proceso");
    };
    assert_eq!(spec.env, [("KIMI_DISABLE_CRON".into(), "1".into())]);
    assert_eq!(spec.args.len(), 8);
    assert!(!spec.args.iter().any(|arg| arg.starts_with("--dangerously")));
    assert!(fake.commands_run().is_empty());

    let home = tempfile::tempdir().unwrap();
    let claude_skills = home.path().join(".claude").join("skills");
    let agents_skills = home.path().join(".agents").join("skills");
    std::fs::create_dir_all(&claude_skills).unwrap();
    std::fs::create_dir_all(&agents_skills).unwrap();
    let mut request = brief_request(true);
    let extra = request.extra_dirs[0].clone();
    request
        .extra_dirs
        .extend([claude_skills.clone(), agents_skills.clone()]);
    let Ok(LaunchSpec::Process(spec)) =
        Adapter.command(&cli(), &request, &FakeIo::default().home(home.path()).io())
    else {
        panic!("kimi lanza un proceso");
    };
    let added: Vec<&str> = spec
        .args
        .windows(2)
        .filter(|pair| pair[0] == "--add-dir")
        .map(|pair| pair[1].as_str())
        .collect();
    assert_eq!(
        added,
        [
            text(request.scratch.as_ref().unwrap()),
            text(&claude_skills),
            text(&agents_skills),
            text(&extra),
        ]
    );
}

#[test]
fn launch_requires_an_absolute_brief_reference() {
    let missing = AdapterError::InvalidRequest(
        "kimi ignora stdin: hace falta brief_ref con la ruta absoluta del brief".into(),
    );
    for brief_ref in [None, Some(PathBuf::from("relativo.brief.md"))] {
        let request = LaunchRequest {
            brief_ref,
            ..contract::launch_request(false)
        };
        assert_eq!(
            Adapter.command(&cli(), &request, &FakeIo::default().io()),
            Err(missing.clone())
        );
    }
    let native = LaunchSpec::Native(NativeSpec {
        tool: "Agent".into(),
        model: "modelo-1".into(),
        effort: None,
        note: String::new(),
    });
    assert_eq!(
        Adapter.input(&native, "brief"),
        Err(AdapterError::Unsupported)
    );
}

#[test]
fn web_server_reads_the_token_and_sends_it_as_bearer_to_the_local_api() {
    let fake = server(&[
        "Kimi Code web 2.8.1",
        "  Token:   secreto-local  ",
        "URL: http://127.0.0.1:4242",
    ])
    .http(USAGE_PATH, Ok(USAGE.as_bytes().to_vec()));
    let data = web::get("kimi".into(), PORT, &fake.io(), USAGE_PATH).unwrap();
    assert_eq!(data["kind"], "ok");
    assert_eq!(
        fake.sessions_spawned(),
        [SessionRequest {
            executable: "kimi".into(),
            args: web_args().to_vec(),
            stdin: false,
            merge_stderr: true,
        }]
    );
    assert!(
        fake.http_requests()
            == [HttpRequest {
                port: PORT,
                path: USAGE_PATH.into(),
                bearer: "secreto-local".into(),
                timeout: Duration::from_secs(30),
            }]
    );
    assert_eq!(fake.session_input(), "");
    assert_ne!(web::free_port().unwrap(), 0);
}

#[test]
fn web_server_failures_are_typed_errors() {
    let token = "Token: t";
    let unsatisfied = |msg: &str| {
        AdapterError::Protocol(format!(
            "kimi web /api/v1/models: respuesta no satisfactoria ({msg})"
        ))
    };
    let no_token = "kimi web no arrancó o no mostró su token";
    let cases = [
        (
            server(&["arrancando", "Token:"]),
            AdapterError::Unavailable(no_token.into()),
        ),
        (
            FakeIo::default().stalled_session(
                "kimi",
                &web_args().each_ref().map(String::as_str),
                &[],
            ),
            AdapterError::Timeout(no_token.into()),
        ),
        (
            FakeIo::default(),
            AdapterError::Unavailable("no se encuentra 'kimi' en PATH".into()),
        ),
        (
            server(&[token]),
            AdapterError::Unavailable("HTTP Error 404: /api/v1/models".into()),
        ),
        (
            server(&[token]).http(
                MODELS_PATH,
                Ok(br#"{"code":1,"msg":"sin sesion"}"#.to_vec()),
            ),
            unsatisfied("sin sesion"),
        ),
        (
            server(&[token]).http(MODELS_PATH, Ok(br#"{"code":0,"data":[]}"#.to_vec())),
            unsatisfied("None"),
        ),
        (
            server(&[token]).http(MODELS_PATH, Ok(b"[]".to_vec())),
            unsatisfied("None"),
        ),
    ];
    for (fake, expected) in cases {
        assert_eq!(
            web::get("kimi".into(), PORT, &fake.io(), MODELS_PATH),
            Err(expected)
        );
    }
    let invalid = server(&[token]).http(MODELS_PATH, Ok(b"no json".to_vec()));
    assert!(matches!(
        web::get("kimi".into(), PORT, &invalid.io(), MODELS_PATH),
        Err(AdapterError::Protocol(_))
    ));
}

fn snapshot(meters: Value, warnings: &[&str]) -> Value {
    json!({"proveedor": "kimi", "fuente": "kimi-usages", "hora": HOUR, "medidores": meters, "avisos": warnings})
}

#[test]
fn quota_reads_every_usage_window_from_the_local_api() {
    let fake = server(&["Token: t"]).http(USAGE_PATH, Ok(USAGE.as_bytes().to_vec()));
    let data = web::get("kimi".into(), PORT, &fake.io(), USAGE_PATH);
    let quota = usage(data, HOUR.into());
    assert_eq!(
        serde_json::to_string(&quota).unwrap(),
        snapshot(
            json!([
                {"id": "limit5h", "limit_id": "kimi", "duracion_min": null, "consumido_pct": 26.8, "restante_pct": 73.2, "reset": "2026-11-05T20:57:19Z", "bloqueado": false},
                {"id": "monthTotal", "limit_id": "kimi", "duracion_min": null, "consumido_pct": 28.6, "restante_pct": 71.4, "reset": "2026-12-04T00:00:00Z", "bloqueado": false}
            ]),
            &[]
        )
        .to_string()
    );
}

#[test]
fn quota_parser_keeps_python_warnings_clamps_and_extra_usage() {
    let parse = |data: Value| serde_json::to_value(usage(Ok(data), HOUR.into())).unwrap();
    assert_eq!(
        parse(json!({"kind": "error"})),
        snapshot(json!([]), &["Kimi devolvió kind=error: cuota desconocida"])
    );
    assert_eq!(
        parse(json!({})),
        snapshot(json!([]), &["Kimi devolvió kind=None: cuota desconocida"])
    );
    let empty = "respuesta de uso de Kimi sin ventanas reconocibles: cuota desconocida";
    assert_eq!(
        parse(
            json!({"kind": "ok", "quota": {"usages": {"a": {"usedRatio": true}, "b": {"usedRatio": "0.5"}, "c": [], "d": {}}}})
        ),
        snapshot(json!([]), &[empty])
    );
    assert_eq!(
        parse(json!({"kind": "ok", "quota": null})),
        snapshot(json!([]), &[empty])
    );
    let clamped = parse(json!({"kind": "ok", "quota": {"usages": {
        "limit7d": {"usedRatio": 1.7},
        "monthCode": {"usedRatio": -0.2, "resetAt": null},
        "limit5h": {"usedRatio": 1}
    }, "extraUsage": {"balance": 3}}}));
    assert_eq!(
        clamped,
        json!({"proveedor": "kimi", "fuente": "kimi-usages", "hora": HOUR, "medidores": [
            {"id": "limit7d", "limit_id": "kimi", "duracion_min": null, "consumido_pct": 100.0, "restante_pct": 0.0, "reset": null, "bloqueado": true},
            {"id": "monthCode", "limit_id": "kimi", "duracion_min": null, "consumido_pct": 0.0, "restante_pct": 100.0, "reset": null, "bloqueado": false},
            {"id": "limit5h", "limit_id": "kimi", "duracion_min": null, "consumido_pct": 100.0, "restante_pct": 0.0, "reset": null, "bloqueado": true}
        ], "avisos": [], "uso_extra": {"nota": "saldo adicional: presupuesto distinto, no es cuota incluida"}})
    );
    assert_eq!(
        serde_json::to_string(&clamped["medidores"][0]["consumido_pct"]).unwrap(),
        "100.0"
    );
    assert_eq!(
        parse(
            json!({"kind": "ok", "quota": {"usages": {"x": {"usedRatio": 0.5}}, "extraUsage": {}}})
        )["uso_extra"],
        Value::Null
    );
}

#[test]
fn quota_resolves_the_executable_before_the_transport() {
    let fake = FakeIo::default();
    contract::assert_quota(
        &Adapter,
        &cli(),
        &fake,
        Err(AdapterError::Unavailable(
            "no se encuentra 'kimi' en PATH".into(),
        )),
    );
    for spawned in fake.sessions_spawned() {
        assert_eq!(spawned.args[..3], ["web", "--no-open", "--port"]);
        assert_ne!(spawned.args[3].parse::<u16>().unwrap(), 0);
        assert!(spawned.merge_stderr && !spawned.stdin);
    }
    assert!(fake.http_requests().is_empty());
    let mut unconfigured = cli();
    unconfigured.ejecutable = None;
    assert!(matches!(
        Adapter.quota(&unconfigured, &fake.io()),
        Err(AdapterError::InvalidRequest(_))
    ));
}

#[test]
fn quota_without_a_server_is_unknown_not_free() {
    let unknown = usage(
        Err(AdapterError::Unavailable("sin servidor".into())),
        HOUR.into(),
    );
    assert_eq!(
        serde_json::to_value(unknown).unwrap(),
        snapshot(
            json!([]),
            &["cuota de Kimi no disponible (sin servidor): desconocida, no libre"],
        )
    );
}

#[test]
fn catalog_maps_the_local_model_list() {
    let body = r#"{"code":0,"data":{"items":[{"model":"kimi-code/k3.1-pro","display_name":"K3.1 Pro","support_efforts":["low","high",3],"default_effort":"high"},{"model":"kimi-code/k3","support_efforts":null},{"model":"","display_name":"vacío"},{"display_name":"sin id"}]}}"#;
    let fake = server(&["Token: t"]).http(MODELS_PATH, Ok(body.as_bytes().to_vec()));
    let catalog = models(&web::get("kimi".into(), PORT, &fake.io(), MODELS_PATH).unwrap());
    assert_eq!(
        catalog,
        [
            CatalogModel {
                id: "kimi-code/k3.1-pro".into(),
                name: "K3.1 Pro".into(),
                efforts: vec!["low".into(), "high".into()],
                is_default: None,
                default_effort: Some("high".into()),
            },
            CatalogModel {
                id: "kimi-code/k3".into(),
                name: "kimi-code/k3".into(),
                efforts: Vec::new(),
                is_default: None,
                default_effort: None,
            },
        ]
    );
    assert_eq!(
        serde_json::to_value(&catalog).unwrap()[0],
        json!({"id": "kimi-code/k3.1-pro", "nombre": "K3.1 Pro", "esfuerzos": ["low", "high"], "esfuerzo_predeterminado": "high"})
    );
    assert_eq!(models(&json!({"items": null})), []);
    contract::assert_catalog(
        &Adapter,
        &cli(),
        &FakeIo::default(),
        Err(AdapterError::Unavailable(
            "no se encuentra 'kimi' en PATH".into(),
        )),
    );
}

fn wire_path(root: &Path, workspace: &str, session: &str) -> PathBuf {
    root.join("sessions")
        .join(workspace)
        .join(session)
        .join("agents")
        .join("main")
        .join("wire.jsonl")
}

fn metadata(value: Value) -> Result<Option<SessionMetadata>, AdapterError> {
    Ok(Some(SessionMetadata(value.as_object().unwrap().clone())))
}

#[test]
fn metadata_reads_profile_permissions_and_tokens_from_the_session_wire() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("kimi-home");
    let run = contract::observed_run(dir.path(), "kimi-cli");
    let session = "session_prueba";
    write(
        &wire_path(&home, "wd_x", session),
        concat!(
            "{\"type\":\"profile.bind\",\"modelAlias\":\"kimi-code/k3.1-pro\",\"thinkingEffort\":\"high\",\"profileName\":\"revisor-solo-lectura\",\"activeToolNames\":[\"Read\",\"Glob\",\"Grep\"]}\n",
            "{\"type\":\"permission.set_mode\",\"mode\":\"auto\"}\n",
            "no es json\n",
            "{\"type\":\"usage.record\",\"usage\":{\"inputOther\":100,\"output\":7}}\n",
            "{\"type\":\"usage.record\",\"usage\":{\"inputOther\":1,\"inputCacheRead\":20,\"inputCacheCreation\":300,\"output\":null}}\n",
            "{\"type\":\"usage.record\",\"usage\":null}\n",
        ),
    );
    write(
        &run.stdout,
        &format!(
            "{}\n{}\nlibre\n{}\n",
            json!({"role": "meta", "type": "system.version", "version": "2.4.1"}),
            json!({"role": "assistant", "content": "Hallazgo: a.ts:3"}),
            json!({"role": "meta", "type": "session.resume_hint", "session_id": session}),
        ),
    );
    let configured = FakeIo::default()
        .var("KIMI_CODE_HOME", home.to_str().unwrap())
        .home(&dir.path().join("otro"));
    contract::assert_metadata(
        &Adapter,
        &run,
        &configured,
        metadata(json!({
            "sesion": session,
            "modelo": "kimi-code/k3.1-pro",
            "esfuerzo": "high",
            "perfil": "revisor-solo-lectura",
            "herramientas": ["Read", "Glob", "Grep"],
            "herramientas_denegadas": null,
            "agents_md": false,
            "modo_permisos": "auto",
            "tokens": {"entrada": 401, "salida": 7, "cache_leida": 20, "total": 408},
            "nota_tokens": "tokens de ejecución, no porcentaje de cuota"
        })),
    );
    contract::assert_final_report(
        &Adapter,
        &run,
        &configured,
        Ok(Some("Hallazgo: a.ts:3".into())),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &FakeIo::default().home(dir.path()),
        metadata(json!({"sesion": session})),
    );

    write(
        &wire_path(&home, "wd_x", session),
        concat!(
            "{\"type\":\"usage.record\",\"usage\":{\"inputOther\":-5,\"inputCacheRead\":\"bad\",\"output\":null}}\n",
            "{\"type\":\"usage.record\",\"usage\":\"no-objeto\"}\n",
        ),
    );
    contract::assert_metadata(
        &Adapter,
        &run,
        &configured,
        metadata(json!({"sesion": session})),
    );
}

#[test]
fn metadata_follows_the_last_resume_hint_under_the_default_home() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "kimi-cli");
    let home = FakeIo::default().home(dir.path());
    write(
        &wire_path(&dir.path().join(".kimi-code"), "wd_demo", SESSION),
        WIRE,
    );
    let first = json!({"role": "meta", "type": "session.resume_hint", "session_id": "otra"});
    write(&run.stdout, &format!("{first}\n{STDOUT}"));
    contract::assert_metadata(
        &Adapter,
        &run,
        &home,
        metadata(json!({
            "sesion": SESSION,
            "modelo": "kimi-demo",
            "esfuerzo": "high",
            "perfil": "default",
            "herramientas": ["Read"],
            "herramientas_denegadas": [],
            "agents_md": false,
            "modo_permisos": "auto",
            "tokens": {"entrada": 12, "salida": 5, "cache_leida": 0, "total": 17},
            "nota_tokens": "tokens de ejecución, no porcentaje de cuota"
        })),
    );
    for (stdout, expected) in [
        (
            format!(
                "{}\n",
                json!({"type": "session.resume_hint", "session_id": "../../secreto"})
            ),
            metadata(json!({"sesion": "../../secreto"})),
        ),
        (
            format!(
                "{}\n",
                json!({"type": "session.resume_hint", "session_id": ""})
            ),
            Ok(None),
        ),
        (
            format!("{first}\n{}\n", json!({"type": "session.resume_hint"})),
            Ok(None),
        ),
        (
            "{\"role\":\"assistant\",\"content\":\"hola\"}\n".into(),
            Ok(None),
        ),
    ] {
        write(&run.stdout, &stdout);
        contract::assert_metadata(&Adapter, &run, &home, expected);
    }
    std::fs::remove_file(&run.stdout).unwrap();
    assert!(matches!(
        Adapter.metadata(&run, &home.io()),
        Err(AdapterError::Unavailable(_))
    ));
}

#[test]
fn final_report_is_the_last_non_blank_assistant_text() {
    let dir = tempfile::tempdir().unwrap();
    let run = contract::observed_run(dir.path(), "kimi-cli");
    let fake = FakeIo::default();
    write(&run.stdout, STDOUT);
    contract::assert_final_report(&Adapter, &run, &fake, Ok(Some("Lectura terminada.".into())));
    write(
        &run.stdout,
        &format!(
            "{STDOUT}{}\n{}\n",
            json!({"role": "assistant", "content": "  \n"}),
            json!({"role": "assistant", "content": ["no es texto"]}),
        ),
    );
    contract::assert_final_report(&Adapter, &run, &fake, Ok(Some("Lectura terminada.".into())));
    write(&run.stdout, "{\"role\":\"tool\",\"content\":\"x\"}\n");
    contract::assert_final_report(&Adapter, &run, &fake, Ok(None));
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
fn quota_errors_on_stderr_are_metadata_and_fail_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = contract::observed_run(dir.path(), "kimi-cli");
    run.outcome = Some(WorkerOutcome {
        state: WorkerExit::Fallido,
        cause: None,
    });
    let fake = FakeIo::default();
    write(&run.stdout, "{\"role\":\"tool\",\"content\":\"x\"}\n");
    write(
        &run.stderr,
        "aviso: reintento\n  Error: 429 Too Many Requests: usage limit reached  \nfin\n",
    );
    let expected = metadata(json!({"error": "Error: 429 Too Many Requests: usage limit reached"}));
    contract::assert_metadata(&Adapter, &run, &fake, expected.clone());
    let observed = expected.unwrap();
    for state in [WorkerExit::Terminado, WorkerExit::Fallido] {
        contract::assert_classification(
            &Adapter,
            &WorkerOutcome { state, cause: None },
            observed.as_ref(),
            None,
            Some(WorkerOutcome {
                state: WorkerExit::Fallido,
                cause: Some("cuota".into()),
            }),
        );
    }
    for outcome in [
        None,
        Some(WorkerOutcome {
            state: WorkerExit::Terminado,
            cause: None,
        }),
    ] {
        run.outcome = outcome;
        contract::assert_metadata(&Adapter, &run, &fake, Ok(None));
    }
    run.outcome = Some(WorkerOutcome {
        state: WorkerExit::Fallido,
        cause: None,
    });
    write(&run.stderr, "aviso: sin conexión\n");
    contract::assert_metadata(&Adapter, &run, &fake, Ok(None));
}

fn state(cwd: &Path, session: &str) -> String {
    json!({"id": session, "cwd": cwd, "createdAt": 1767348000000u64}).to_string()
}

fn session_run(dir: &Path, session: Option<&str>) -> ObservedRun {
    ObservedRun {
        session_id: session.map(str::to_owned),
        ..contract::observed_run(dir, "kimi-cli")
    }
}

#[test]
fn transcript_sources_add_the_wire_verified_by_hint_and_session_state() {
    let stdout = |run: &ObservedRun| TranscriptSource {
        identity: "stdout".into(),
        priority: 0,
        location: TranscriptLocation::OwnedLog(run.stdout.clone()),
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join(".kimi-code");
    let wire = wire_path(&root, "wd_demo", SESSION);
    let state_path = wire.ancestors().nth(3).unwrap().join("state.json");
    let home = FakeIo::default().home(dir.path());
    let both = |run: &ObservedRun| {
        vec![
            stdout(run),
            TranscriptSource {
                identity: "wire".into(),
                priority: 1,
                location: TranscriptLocation::ExternalJsonl(wire.clone()),
            },
        ]
    };

    let run = session_run(dir.path(), None);
    contract::assert_transcript_sources(&Adapter, &run, &home, &[stdout(&run)]);
    write(&run.stdout, STDOUT);
    write(&wire, WIRE);
    contract::assert_transcript_sources(&Adapter, &run, &home, &[stdout(&run)]);
    write(&state_path, &state(dir.path(), SESSION));
    for session in [None, Some(SESSION)] {
        let run = session_run(dir.path(), session);
        contract::assert_transcript_sources(&Adapter, &run, &home, &both(&run));
    }
    let configured = FakeIo::default()
        .var("KIMI_CODE_HOME", root.to_str().unwrap())
        .home(&dir.path().join("otro"));
    contract::assert_transcript_sources(&Adapter, &run, &configured, &both(&run));

    let relative = FakeIo::default()
        .var("KIMI_CODE_HOME", "relativo")
        .home(dir.path());
    for (run, fake) in [
        (session_run(dir.path(), Some("otra")), &home),
        (session_run(dir.path(), None), &relative),
        (session_run(dir.path(), None), &FakeIo::default()),
    ] {
        contract::assert_transcript_sources(&Adapter, &run, fake, &[stdout(&run)]);
    }
    for mismatch in [
        state(&dir.path().join("otro"), SESSION),
        state(dir.path(), "otra"),
        "no es json".into(),
    ] {
        write(&state_path, &mismatch);
        contract::assert_transcript_sources(&Adapter, &run, &home, &[stdout(&run)]);
    }
    write(&state_path, &state(dir.path(), SESSION));
    write(&wire_path(&root, "wd_otro", SESSION), WIRE);
    contract::assert_transcript_sources(&Adapter, &run, &home, &[stdout(&run)]);
}

fn event(id: &str, kind: &str, content: Value) -> Value {
    json!({"id": id, "agentId": launch(), "parentAgentId": "root", "role": "implementation", "provider": "kimi", "model": "modelo-1", "effort": "high", "kind": kind, "content": content})
}

fn read_call() -> Value {
    json!({"callId": "call_demo_kimi", "name": "Read", "inputSummary": "src/main.rs", "console": null})
}

fn read_output() -> Value {
    json!({"callId": "call_demo_kimi", "output": "fn main() {}", "isError": false})
}

#[test]
fn normalize_stdout_blocks_and_tool_results() {
    contract::assert_normalized(
        &Adapter,
        &contract::records("stdout", STDOUT),
        &[
            json!({"id": "tool:call_demo_kimi", "timestampSource": "received", "kind": "tool_use", "content": read_call()}),
            event("tool:call_demo_kimi:result", "tool_result", read_output()),
            event(
                "stdout:219",
                "message",
                json!({"speaker": "assistant", "text": "Lectura terminada.", "provisional": false}),
            ),
        ],
    );
}

#[test]
fn normalize_wire_shares_tool_keys_and_closes_the_turn() {
    contract::assert_normalized(
        &Adapter,
        &contract::records("wire", WIRE),
        &[
            json!({"id": "wire:467", "timestamp": "2026-01-02T10:00:01Z", "timestampSource": "provider", "kind": "message", "content": {"speaker": "user", "text": "Lee src/main.rs", "provisional": false}}),
            json!({"id": "tool:call_demo_kimi", "timestamp": "2026-01-02T10:00:03Z", "kind": "tool_use", "content": read_call()}),
            json!({"id": "tool:call_demo_kimi:result", "timestamp": "2026-01-02T10:00:04Z", "kind": "tool_result", "content": read_output()}),
            event(
                "wire:2644",
                "result",
                json!({"scope": "turn", "outcome": "succeeded", "summary": null, "exitCode": null}),
            ),
        ],
    );
}

#[test]
fn normalize_tool_variants_failures_and_bounds() {
    let secret = format!("clave sk-{}", "B".repeat(20));
    let long = format!("{} {secret}", "x".repeat(TEXT_LIMIT));
    let loop_event = |event: Value| json!({"type": "context.append_loop_event", "event": event});
    let lines = [
        json!({"role": "assistant", "content": long, "tool_calls": [
            {"id": "call_a", "function": {"name": "Shell", "arguments": "ls -la"}},
            {"id": "call_b", "function": {"name": "Glob", "arguments": "{\"pattern\":\"*.rs\",\"path\":\"src\"}"}},
            {"function": {"name": "sin id"}}
        ]}),
        json!({"role": "tool", "tool_call_id": "call_a", "content": [{"type": "text", "text": secret}, {"type": "image"}]}),
        json!({"role": "tool", "content": "sin llamada"}),
        json!({"role": "assistant", "content": "   "}),
        json!({"role": "user", "content": "eco"}),
        loop_event(
            json!({"type": "tool.result", "toolCallId": "call_b", "result": {"output": "denegado", "isError": true}}),
        ),
        loop_event(json!({"type": "tool.call", "name": "Read"})),
        loop_event(
            json!({"type": "content.part", "toolCallId": "call_b", "part": {"type": "text", "text": "x"}}),
        ),
        json!({"type": "turn.ended", "reason": "cancelled", "time": "no es número"}),
        json!({"type": "turn.ended", "reason": "error"}),
        json!({"type": "turn.ended"}),
        json!({"type": "turn.prompt", "input": [{"type": "image"}]}),
        json!({"role": "assistant", "type": "turn.ended", "reason": "completed"}),
    ];
    let records: Vec<_> = lines
        .iter()
        .enumerate()
        .map(|(offset, line)| contract::record("mezcla", offset as u64, &line.to_string()))
        .collect();
    let turn = |id: &str, outcome: &str| json!({"id": id, "timestampSource": "received", "kind": "result", "content": {"scope": "turn", "outcome": outcome, "summary": null, "exitCode": null}});
    contract::assert_normalized(
        &Adapter,
        &records,
        &[
            json!({"id": "mezcla:0", "kind": "message"}),
            json!({"id": "tool:call_a", "content": {"callId": "call_a", "name": "Shell", "inputSummary": "ls -la", "console": null}}),
            json!({"id": "tool:call_b", "content": {"callId": "call_b", "name": "Glob", "inputSummary": "{\"pattern\":\"*.rs\",\"path\":\"src\"}", "console": null}}),
            json!({"id": "tool:call_a:result", "content": {"callId": "call_a", "output": "clave [redactado]", "isError": false}}),
            json!({"id": "tool:call_b:result", "content": {"callId": "call_b", "output": "denegado", "isError": true}}),
            turn("mezcla:8", "canceled"),
            turn("mezcla:9", "failed"),
        ],
    );
}
