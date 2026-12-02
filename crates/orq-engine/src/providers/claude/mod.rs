pub mod transcript;

#[cfg(test)]
mod provider_contract_claude;

use std::time::Duration;

use chrono::SecondsFormat;
use orq_core::config::Integration;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use serde_json::{Map, Value, json};

use super::{
    AdapterError, Availability, CommandRequest, LaunchRequest, LaunchSpec, NativeSpec,
    ObservedEvent, ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo,
    QuotaSnapshot, SessionMetadata, StdinKind, TranscriptContext, TranscriptRecord,
    TranscriptSource, probe_version,
};

pub struct Adapter;

const AGENT: &str = "claude-agent";
const CLI: &str = "claude-cli";
const QUOTA_SOURCE: &str = "claude-usage";
const QUOTA_TIMEOUT: Duration = Duration::from_secs(60);
const QUOTA_ARGS: [&str; 5] = [
    "-p",
    "/usage",
    "--output-format",
    "stream-json",
    "--verbose",
];
const NATIVE_TOOL: &str = "Agent";
const NATIVE_NOTE: &str = "Comprueba modelo y esfuerzo efectivos en los metadatos de la tarea; el alias puede resolver a otra versión. Revisión: sin herramientas de edición.";
const NATIVE_PENDING: &str = "comprobar en la sesión: esquema real de la herramienta Agent";
const UNKNOWN_QUOTA: &str = "tratar la cuota como desconocida, no como libre";

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "claude",
    name: "Claude",
    color: "#C15F3C",
    icon: "✳",
    integrations: &[
        IntegrationDescriptor {
            id: AGENT,
            kind: IntegrationKind::Nativo,
            verified: true,
            executables: &[],
            features: &[],
            quota_source: None,
            brief_by_file: false,
        },
        IntegrationDescriptor {
            id: CLI,
            kind: IntegrationKind::Cli,
            verified: true,
            executables: &["claude"],
            features: &[ProviderFeature::SessionMetadata],
            quota_source: Some(QUOTA_SOURCE),
            brief_by_file: false,
        },
    ],
};

fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn executable(integration: &Integration) -> Result<String, AdapterError> {
    integration.ejecutable.clone().ok_or_else(|| {
        AdapterError::InvalidRequest(format!(
            "la integración {} no declara 'ejecutable'",
            integration.adaptador
        ))
    })
}

fn native_probe(integration: &Integration, request: &ProbeRequest) -> Availability {
    match (
        present(&integration.solo_desde),
        present(&request.orchestrator),
    ) {
        (Some(required), Some(orchestrator)) if orchestrator != required => {
            Availability::failed(format!("solo disponible con orquestador {required}"))
        }
        _ => Availability {
            ok: None,
            version: None,
            detail: Some(Some(NATIVE_PENDING.into())),
        },
    }
}

fn native_spec(request: &LaunchRequest) -> NativeSpec {
    NativeSpec {
        tool: NATIVE_TOOL.into(),
        model: present(&request.alias).unwrap_or(&request.model).into(),
        effort: present(&request.effort).map(str::to_owned),
        note: NATIVE_NOTE.into(),
    }
}

fn process_spec(
    integration: &Integration,
    request: &LaunchRequest,
) -> Result<ProcessSpec, AdapterError> {
    let mut args = vec![
        "-p".to_string(),
        "--model".into(),
        request.model.clone(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
    ];
    if let Some(effort) = present(&request.effort) {
        args.extend(["--effort".into(), effort.into()]);
    }
    if request.read_only {
        args.extend(["--permission-mode".into(), "plan".into()]);
    } else if request.unsandboxed_authorized {
        args.push("--dangerously-skip-permissions".into());
    }
    for dir in &request.extra_dirs {
        let dir = dir
            .to_str()
            .ok_or_else(|| AdapterError::InvalidRequest("ruta no UTF-8".into()))?;
        args.extend(["--add-dir".into(), dir.into()]);
    }
    Ok(ProcessSpec {
        executable: executable(integration)?,
        args,
        env: Vec::new(),
        stdin: StdinKind::Brief,
        brief_by_file: false,
        resources: Vec::new(),
    })
}

fn snapshot(observed_at: String, warning: Option<String>) -> QuotaSnapshot {
    QuotaSnapshot {
        provider: DESCRIPTOR.id.into(),
        source: QUOTA_SOURCE.into(),
        observed_at,
        meters: Vec::new(),
        warnings: warning.into_iter().collect(),
        extra_usage: None,
    }
}

fn usage_report(event: &Value) -> Option<&Map<String, Value>> {
    [&event["usage_report"], &event["message"]["usage_report"]]
        .into_iter()
        .find_map(|report| report.as_object().filter(|report| !report.is_empty()))
}

fn remaining(percent: &Value) -> Value {
    match percent.as_i64() {
        Some(percent) => json!(100i64.saturating_sub(percent).max(0)),
        None => match 100.0 - percent.as_f64().unwrap_or_default() {
            remaining if remaining > 0.0 => json!(remaining),
            _ => json!(0),
        },
    }
}

fn meter(limit: &Value) -> Option<Map<String, Value>> {
    let percent = limit.get("percent").filter(|percent| percent.is_number())?;
    let field = |key: &str| limit.get(key).cloned().unwrap_or(Value::Null);
    let meter = json!({
        "id": field("kind"),
        "grupo": field("group"),
        "scope": field("scope"),
        "consumido_pct": percent,
        "restante_pct": remaining(percent),
        "reset": field("resets_at"),
        "severidad": field("severity"),
        "bloqueado": percent.as_f64().is_some_and(|percent| percent >= 100.0),
    });
    meter.as_object().cloned()
}

fn parse_usage(stdout: &str, observed_at: String) -> QuotaSnapshot {
    let Some(report) = transcript::json_lines(stdout)
        .filter_map(|event| usage_report(&event).cloned())
        .next_back()
    else {
        return snapshot(
            observed_at,
            Some(format!("sin usage_report: {UNKNOWN_QUOTA}")),
        );
    };
    let rate_limits = report.get("rate_limits").unwrap_or(&Value::Null);
    let limits = rate_limits["limits"]
        .as_array()
        .filter(|limits| !limits.is_empty());
    let mut snapshot = snapshot(
        observed_at,
        limits
            .is_none()
            .then(|| "rate_limits vacío o null: no prueba capacidad ilimitada".into()),
    );
    snapshot.meters = limits.into_iter().flatten().filter_map(meter).collect();
    snapshot.extra_usage = rate_limits["extra_usage"]
        .as_object()
        .filter(|extra| !extra.is_empty())
        .and_then(|extra| {
            json!({
                "habilitado": extra.get("is_enabled").cloned().unwrap_or(Value::Null),
                "nota": "presupuesto distinto; no es cuota incluida",
            })
            .as_object()
            .cloned()
        });
    snapshot
}

impl ProviderAdapter for Adapter {
    fn descriptor(&self) -> &'static ProviderDescriptor {
        &DESCRIPTOR
    }

    fn probe(
        &self,
        integration: &Integration,
        request: &ProbeRequest,
        io: &ProviderIo,
    ) -> Result<Availability, AdapterError> {
        match integration.adaptador.as_str() {
            AGENT => Ok(native_probe(integration, request)),
            _ => probe_version(integration, io),
        }
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        _io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        match integration.adaptador.as_str() {
            AGENT => Ok(LaunchSpec::Native(native_spec(request))),
            _ => process_spec(integration, request).map(LaunchSpec::Process),
        }
    }

    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError> {
        match launch {
            LaunchSpec::Process(_) => Ok(brief.as_bytes().to_vec()),
            LaunchSpec::Native(_) => Err(AdapterError::Unsupported),
        }
    }

    fn quota(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        if integration.adaptador != CLI {
            return Ok(None);
        }
        let request = CommandRequest {
            executable: executable(integration)?,
            args: QUOTA_ARGS.map(String::from).to_vec(),
            stdin: None,
            timeout: QUOTA_TIMEOUT,
        };
        let observed_at = io
            .environment
            .now()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        match io.commands.run(&request) {
            Ok(output) => Ok(Some(parse_usage(
                &String::from_utf8_lossy(&output.stdout),
                observed_at,
            ))),
            Err(AdapterError::Timeout(detail)) => Ok(Some(snapshot(
                observed_at,
                Some(format!("/usage: {detail}; {UNKNOWN_QUOTA}")),
            ))),
            Err(error) => Err(error),
        }
    }

    fn metadata(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        if run.integration != CLI {
            return Ok(None);
        }
        transcript::session_metadata(run, io)
    }

    fn transcript_sources(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        transcript::sources(run, io)
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Ok(transcript::normalize(record, context))
    }
}
