use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, Utc};
use orq_core::config::{Integration, validate_providers};
use orq_core::event::{
    EventBody, INPUT_SUMMARY_LIMIT, Message, ResultOutcome, ResultScope, Speaker, TEXT_LIMIT,
    ToolUse, TurnResult,
};
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use serde_json::{Map, Value, json};

use super::{FakeIo, output, provider_contract};
use crate::providers::{
    AdapterError, Availability, CatalogModel, CommandRequest, LaunchRequest, LaunchSpec,
    ObservedEvent, ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo,
    QuotaSnapshot, REGISTRY, RecordPayload, Registry, StdinKind, TranscriptContext,
    TranscriptLocation, TranscriptRecord, TranscriptSource, bounded_text, probe_version,
};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const REPORT_BYTES: u64 = 1 << 20;

struct Fictional;

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "ficticio",
    name: "Ficticio",
    color: "#3B6C75",
    icon: "✦",
    integrations: &[IntegrationDescriptor {
        id: "ficticio-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["ficticio"],
        features: &[ProviderFeature::Catalog, ProviderFeature::FinalReport],
        quota_source: Some("ficticio-uso"),
        brief_by_file: false,
    }],
};

static ADAPTERS: LazyLock<Vec<&'static dyn ProviderAdapter>> = LazyLock::new(|| {
    REGISTRY
        .adapters()
        .iter()
        .copied()
        .chain([&Fictional as &dyn ProviderAdapter])
        .collect()
});

fn registry() -> Registry<'static> {
    Registry::new(&ADAPTERS)
}

fn executable(integration: &Integration) -> Result<String, AdapterError> {
    integration
        .ejecutable
        .clone()
        .ok_or_else(|| AdapterError::InvalidRequest("falta 'ejecutable'".into()))
}

fn run_json(
    integration: &Integration,
    io: &ProviderIo,
    command: &str,
) -> Result<Value, AdapterError> {
    let output = io.commands.run(&CommandRequest {
        executable: executable(integration)?,
        args: vec![command.into(), "--json".into()],
        stdin: None,
        timeout: COMMAND_TIMEOUT,
    })?;
    serde_json::from_slice(&output.stdout)
        .map_err(|error| AdapterError::Protocol(error.to_string()))
}

impl ProviderAdapter for Fictional {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        integration: &Integration,
        _request: &ProbeRequest,
        io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        probe_version(integration, io)
    }

    fn catalog(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<Vec<CatalogModel>>, AdapterError> {
        serde_json::from_value(run_json(integration, io, "modelos")?)
            .map(Some)
            .map_err(|error| AdapterError::Protocol(error.to_string()))
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        let mut args = vec!["--modelo".to_string(), request.model.clone()];
        if let Some(effort) = &request.effort {
            args.extend(["--esfuerzo".to_string(), effort.clone()]);
        }
        if request.read_only {
            args.push("--solo-lectura".into());
        }
        Ok(LaunchSpec::Process(ProcessSpec {
            executable: executable(integration)?,
            args,
            env: Vec::new(),
            stdin: StdinKind::Brief,
            brief_by_file: false,
            resources: Vec::new(),
        }))
    }

    fn input(&self, _launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError> {
        Ok(brief.as_bytes().to_vec())
    }

    fn quota(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        let mut snapshot = QuotaSnapshot {
            provider: DESCRIPTOR.id.into(),
            source: "ficticio-uso".into(),
            observed_at: io.environment.now().to_rfc3339(),
            meters: Vec::new(),
            warnings: Vec::new(),
            extra_usage: None,
        };
        match run_json(integration, io, "uso").map(|usage| usage["restante_pct"].as_f64()) {
            Ok(Some(remaining)) => {
                let mut meter = Map::new();
                meter.insert("id".into(), json!("uso"));
                meter.insert("restante_pct".into(), json!(remaining));
                snapshot.meters.push(meter);
            }
            Ok(None) => snapshot
                .warnings
                .push("uso sin restante_pct: desconocida".into()),
            Err(error) => snapshot.warnings.push(format!(
                "uso no disponible ({error}): desconocida, no libre"
            )),
        }
        Ok(Some(snapshot))
    }

    fn final_report(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<String>, AdapterError> {
        let stdout = io.files.read(&run.stdout, REPORT_BYTES)?;
        Ok(String::from_utf8_lossy(&stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["tipo"] == "resultado")
            .filter_map(|event| event["texto"].as_str().map(str::to_owned))
            .next_back())
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        Ok(vec![TranscriptSource {
            identity: "stdout".into(),
            priority: 0,
            location: TranscriptLocation::OwnedLog(run.stdout.clone()),
        }])
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        let RecordPayload::Json(event) = &record.payload else {
            return Ok(Vec::new());
        };
        let text = |key: &str| {
            event[key]
                .as_str()
                .map(|text| bounded_text(text, TEXT_LIMIT))
        };
        let body = match event["tipo"].as_str() {
            Some("mensaje") => text("texto").map(|text| {
                EventBody::Message(Message {
                    speaker: Speaker::Assistant,
                    text,
                    provisional: false,
                })
            }),
            Some("herramienta") => event["id"].as_str().map(|call_id| {
                EventBody::ToolUse(ToolUse {
                    call_id: bounded_text(call_id, TEXT_LIMIT),
                    name: text("nombre").unwrap_or_default(),
                    input_summary: bounded_text(&event["entrada"].to_string(), INPUT_SUMMARY_LIMIT),
                })
            }),
            Some("resultado") => Some(EventBody::Result(TurnResult {
                scope: ResultScope::Turn,
                outcome: ResultOutcome::Succeeded,
                summary: text("texto"),
                exit_code: None,
            })),
            _ => None,
        };
        let timestamp = event["hora"]
            .as_str()
            .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
            .map(|time| time.with_timezone(&Utc));
        let id = format!("{}:{}", record.source, record.offset);
        Ok(body
            .map(|body| ObservedEvent {
                event: context.event(id.clone(), timestamp, body),
                dedup_key: id,
            })
            .into_iter()
            .collect())
    }
}

provider_contract!(Fictional, registry());

fn integration() -> Integration {
    super::integration_config("ficticio-cli", "ficticio")
}

#[test]
fn provider_contract_fictional_probe() {
    let request = ProbeRequest::default();
    let installed = FakeIo::default().command(
        "ficticio",
        &["--version"],
        Ok(output(0, "ficticio 1.2.3\nextra\n", "")),
    );
    super::assert_probe(
        &Fictional,
        &integration(),
        &request,
        &installed,
        json!({"ok": true, "version": "ficticio 1.2.3", "detalle": null}),
    );
    let broken = FakeIo::default().command(
        "ficticio",
        &["--version"],
        Ok(output(3, "", &format!("  {}  ", "e".repeat(400)))),
    );
    super::assert_probe(
        &Fictional,
        &integration(),
        &request,
        &broken,
        json!({"ok": false, "version": null, "detalle": "e".repeat(300)}),
    );
    super::assert_probe(
        &Fictional,
        &integration(),
        &request,
        &FakeIo::default(),
        json!({"ok": false, "detalle": "no se encuentra 'ficticio' en PATH"}),
    );
}

#[test]
fn provider_contract_fictional_catalog_and_quota() {
    let fake = FakeIo::default()
        .command(
            "ficticio",
            &["modelos", "--json"],
            Ok(output(
                0,
                r#"[{"id":"modelo-1","nombre":"Modelo 1","esfuerzos":["low","high"],"predeterminado":true}]"#,
                "",
            )),
        )
        .command(
            "ficticio",
            &["uso", "--json"],
            Ok(output(0, r#"{"restante_pct":42.5}"#, "")),
        );
    super::assert_catalog(
        &Fictional,
        &integration(),
        &fake,
        Ok(Some(vec![CatalogModel {
            id: "modelo-1".into(),
            name: "Modelo 1".into(),
            efforts: vec!["low".into(), "high".into()],
            is_default: Some(true),
            default_effort: None,
        }])),
    );
    let quota = Fictional
        .quota(&integration(), &fake.io())
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&quota).unwrap(),
        json!({"proveedor": "ficticio", "fuente": "ficticio-uso", "hora": "2026-12-02T18:00:00+00:00", "medidores": [{"id": "uso", "restante_pct": 42.5}], "avisos": []})
    );
    super::assert_quota(&Fictional, &integration(), &fake, Ok(Some(quota)));
    let stalled = FakeIo::default().command(
        "ficticio",
        &["uso", "--json"],
        Err(AdapterError::Timeout("sin respuesta en 30 s".into())),
    );
    super::assert_unknown_quota(&Fictional, &integration(), &stalled);
    super::assert_unknown_quota(&Fictional, &integration(), &FakeIo::default());
    assert_eq!(
        Fictional.catalog(&integration(), &FakeIo::default().io()),
        Err(AdapterError::Unavailable(
            "no se encuentra 'ficticio' en PATH".into()
        ))
    );
}

#[test]
fn provider_contract_fictional_launch_translates_effort_and_read_only() {
    let fake = FakeIo::default();
    let brief = "Implementa la pista.\nCon acentos: áéíóú.";
    let base = super::process_spec("ficticio");
    super::assert_process_launch(
        &Fictional,
        &integration(),
        &super::launch_request(false),
        &fake,
        brief,
        &ProcessSpec {
            args: ["--modelo", "modelo-1", "--esfuerzo", "high"]
                .map(String::from)
                .to_vec(),
            ..base.clone()
        },
        brief.as_bytes(),
    );
    super::assert_process_launch(
        &Fictional,
        &integration(),
        &super::launch_request(true),
        &fake,
        brief,
        &ProcessSpec {
            args: [
                "--modelo",
                "modelo-1",
                "--esfuerzo",
                "high",
                "--solo-lectura",
            ]
            .map(String::from)
            .to_vec(),
            ..base
        },
        brief.as_bytes(),
    );
    assert!(fake.commands_run().is_empty());
}

#[test]
fn provider_contract_fictional_report_and_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let run = super::observed_run(dir.path(), "ficticio-cli");
    let stdout = concat!(
        "{\"tipo\":\"mensaje\",\"texto\":\"Reviso los datos.\",\"hora\":\"2026-12-02T17:59:00Z\"}\n",
        "{\"tipo\":\"herramienta\",\"id\":\"call_1\",\"nombre\":\"Leer\",\"entrada\":{\"ruta\":\"README.md\"}}\n",
        "{\"tipo\":\"latido\"}\n",
        "{\"tipo\":\"resultado\",\"texto\":\"Listo\"}\n",
        "{\"tipo\":\"mensaje\",\"tex",
    );
    std::fs::write(&run.stdout, stdout).unwrap();
    let fake = FakeIo::default();
    super::assert_final_report(&Fictional, &run, &fake, Ok(Some("Listo".into())));
    super::assert_transcript_sources(
        &Fictional,
        &run,
        &fake,
        &[TranscriptSource {
            identity: "stdout".into(),
            priority: 0,
            location: TranscriptLocation::OwnedLog(run.stdout.clone()),
        }],
    );
    super::assert_normalized(
        &Fictional,
        &super::records("stdout", stdout),
        &[
            json!({"id": "stdout:0", "timestamp": "2026-12-02T17:59:00Z", "timestampSource": "provider", "kind": "message", "content": {"speaker": "assistant", "text": "Reviso los datos.", "provisional": false}}),
            json!({"id": "stdout:77", "timestampSource": "received", "kind": "tool_use", "content": {"callId": "call_1", "name": "Leer", "inputSummary": "{\"ruta\":\"README.md\"}"}}),
            json!({"id": "stdout:179", "kind": "result", "content": {"scope": "turn", "outcome": "succeeded", "summary": "Listo", "exitCode": null}}),
        ],
    );
}

#[test]
fn provider_contract_fictional_extends_without_touching_other_modules() {
    let registry = registry();
    let document = super::provider_document(&Fictional);
    assert!(validate_providers(&document, &registry.validation()).is_empty());
    let production = validate_providers(&document, &REGISTRY.validation());
    assert_eq!(production.len(), 1, "{production:?}");
    assert!(
        production[0].starts_with(
            "proveedores[ficticio].integraciones[0].adaptador: 'ficticio-cli' no registrado"
        ),
        "{production:?}"
    );

    assert!(REGISTRY.find("ficticio-cli").is_none());
    assert_eq!(
        REGISTRY.find_or_generic("ficticio-cli").descriptor().id,
        "generico"
    );
    let projected: Vec<_> = registry
        .descriptors()
        .map(|descriptor| serde_json::to_value(descriptor).unwrap())
        .collect();
    assert!(
        projected.contains(
            &json!({"id": "ficticio", "name": "Ficticio", "color": "#3B6C75", "icon": "✦"})
        )
    );
    assert_eq!(projected.len(), REGISTRY.descriptors().count() + 1);
    assert_eq!(
        registry.provider_for(["ficticio-cli"]).unwrap().id,
        "ficticio"
    );

    let fake = FakeIo::default().command("ficticio", &["--version"], Ok(output(0, "1.0", "")));
    let adapter = registry.find("ficticio-cli").unwrap();
    assert_eq!(
        adapter.probe(&integration(), &ProbeRequest::default(), &fake.io()),
        Ok(Availability {
            ok: Some(true),
            version: Some(Some("1.0".into())),
            detail: Some(None),
        })
    );
}
