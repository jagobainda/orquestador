mod app_server;
pub mod transcript;

#[cfg(test)]
mod provider_contract_codex;

use std::path::Path;

use chrono::{DateTime, SecondsFormat};
use orq_core::config::Integration;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use orq_core::python::python_truth;
use serde_json::{Map, Value, json};

use self::app_server::AppServer;
use super::{
    AdapterError, Availability, CatalogModel, LaunchRequest, LaunchSpec, NpmShim, ObservedEvent,
    ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo, QuotaSnapshot,
    SessionMetadata, StdinKind, TranscriptContext, TranscriptRecord, TranscriptSource,
    WorkerOutcome, executable, probe_version, quota_failure, remaining, utf8,
};

pub struct Adapter;

const QUOTA_SOURCE: &str = "codex-app-server";
const RATE_LIMITS: &str = "account/rateLimits/read";
const MODEL_LIST: &str = "model/list";
const CATALOG_PAGES: usize = 20;
const CATALOG_PAGE_SIZE: u64 = 50;
const DEFAULT_LIMIT: &str = "codex";
const WINDOWS: [&str; 2] = ["primary", "secondary"];
const UNKNOWN_QUOTA: &str = "cuota desconocida, no libre";
const BLOCKED_WARNING: &str = "ordinaryUsageAllowed=false: uso ordinario bloqueado";
const CREDITS_WARNING: &str =
    "hay créditos de reinicio de límites: no los consumas sin autorización del usuario";

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "codex",
    name: "Codex",
    color: "#2E6F8E",
    icon: "◎",
    integrations: &[IntegrationDescriptor {
        id: "codex-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["codex"],
        features: &[
            ProviderFeature::Catalog,
            ProviderFeature::SessionMetadata,
            ProviderFeature::ResultClassification,
            ProviderFeature::FinalReport,
        ],
        quota_source: Some(QUOTA_SOURCE),
        brief_by_file: false,
    }],
};

fn in_git_repo(dir: &Path, io: &ProviderIo) -> bool {
    dir.ancestors()
        .any(|ancestor| io.files.exists(&ancestor.join(".git")))
}

fn process_spec(
    integration: &Integration,
    request: &LaunchRequest,
    io: &ProviderIo,
) -> Result<ProcessSpec, AdapterError> {
    let mut args = vec![
        "exec".to_string(),
        "--json".into(),
        "-m".into(),
        request.model.clone(),
    ];
    if let Some(effort) = request
        .effort
        .as_deref()
        .filter(|effort| !effort.is_empty())
    {
        args.extend(["-c".into(), format!("model_reasoning_effort={effort}")]);
    }
    if request.read_only {
        args.extend(["-s".into(), "read-only".into()]);
    } else if request.unsandboxed_authorized {
        args.push("--dangerously-bypass-approvals-and-sandbox".into());
    } else {
        args.extend(["-s".into(), "workspace-write".into()]);
    }
    if !in_git_repo(&request.project, io) {
        args.push("--skip-git-repo-check".into());
    }
    args.extend(["-C".into(), utf8(&request.project)?]);
    if !request.read_only {
        for dir in request.scratch.iter().chain(&request.extra_dirs) {
            if !dir.as_os_str().is_empty() {
                args.extend(["--add-dir".into(), utf8(dir)?]);
            }
        }
    }
    args.push("-".into());
    Ok(ProcessSpec {
        executable: executable(integration)?,
        args,
        env: Vec::new(),
        stdin: StdinKind::Brief,
        brief_by_file: false,
        resources: Vec::new(),
    })
}

fn snapshot(observed_at: String) -> QuotaSnapshot {
    QuotaSnapshot {
        provider: DESCRIPTOR.id.into(),
        source: QUOTA_SOURCE.into(),
        observed_at,
        meters: Vec::new(),
        warnings: Vec::new(),
        extra_usage: None,
    }
}

fn reset(seconds: &Value) -> Value {
    let time = match seconds.as_i64() {
        Some(seconds) => DateTime::from_timestamp(seconds, 0),
        None => seconds.as_f64().and_then(|seconds| {
            DateTime::from_timestamp_micros((seconds * 1_000_000.0).round() as i64)
        }),
    };
    time.map_or(Value::Null, |time| {
        let format = if time.timestamp_subsec_micros() == 0 {
            SecondsFormat::Secs
        } else {
            SecondsFormat::Micros
        };
        json!(time.to_rfc3339_opts(format, false))
    })
}

fn limits_by_id(result: &Value) -> Map<String, Value> {
    let non_empty = |value: &Value| {
        value
            .as_object()
            .filter(|fields| !fields.is_empty())
            .cloned()
    };
    non_empty(&result["rateLimitsByLimitId"])
        .or_else(|| {
            non_empty(&result["rateLimits"]).map(|limits| {
                let id = limits
                    .get("limitId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .unwrap_or(DEFAULT_LIMIT)
                    .to_owned();
                Map::from_iter([(id, Value::Object(limits))])
            })
        })
        .unwrap_or_default()
}

fn parse_rate_limits(result: &Value, observed_at: String) -> QuotaSnapshot {
    let mut snapshot = snapshot(observed_at);
    let limits = limits_by_id(result);
    if limits.is_empty() {
        snapshot
            .warnings
            .push(format!("rateLimits null: {UNKNOWN_QUOTA}"));
    }
    let all_blocked = result["ordinaryUsageAllowed"] == false;
    if all_blocked {
        snapshot.warnings.push(BLOCKED_WARNING.into());
    }
    for (limit_id, limit) in &limits {
        let blocked = all_blocked || !limit["rateLimitReachedType"].is_null();
        for window_name in WINDOWS {
            let window = &limit[window_name];
            let used = &window["usedPercent"];
            if !used.is_number() {
                continue;
            }
            if let Value::Object(meter) = json!({
                "id": format!("{limit_id}:{window_name}"),
                "limit_id": limit_id,
                "nombre": limit["limitName"],
                "duracion_min": window["windowDurationMins"],
                "consumido_pct": used,
                "restante_pct": remaining(used),
                "reset": reset(&window["resetsAt"]),
                "bloqueado": blocked || used.as_f64().is_some_and(|used| used >= 100.0),
            }) {
                snapshot.meters.push(meter);
            }
        }
    }
    if python_truth(&result["rateLimitResetCredits"]) {
        snapshot.warnings.push(CREDITS_WARNING.into());
    }
    snapshot
}

fn catalog_model(model: &Value) -> Option<CatalogModel> {
    let id = [&model["id"], &model["model"]]
        .into_iter()
        .find_map(|id| id.as_str().filter(|id| !id.is_empty()))?;
    Some(CatalogModel {
        id: id.into(),
        name: model["displayName"].as_str().unwrap_or(id).into(),
        efforts: model["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|effort| {
                effort
                    .get("reasoningEffort")
                    .unwrap_or(effort)
                    .as_str()
                    .map(str::to_owned)
            })
            .collect(),
        is_default: model["isDefault"].as_bool(),
        default_effort: None,
    })
}

fn list_models(server: &mut AppServer) -> Result<Vec<CatalogModel>, AdapterError> {
    let mut models = Vec::new();
    let mut cursor = None;
    for _ in 0..CATALOG_PAGES {
        let mut params = json!({"limit": CATALOG_PAGE_SIZE, "includeHidden": false});
        if let Some(cursor) = cursor {
            params["cursor"] = cursor;
        }
        let page = server.call(MODEL_LIST, Some(params))?;
        models.extend(
            page["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(catalog_model),
        );
        cursor = Some(page["nextCursor"].clone()).filter(python_truth);
        if cursor.is_none() {
            break;
        }
    }
    Ok(models)
}

impl ProviderAdapter for Adapter {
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
        AppServer::run(executable(integration)?, io, list_models).map(Some)
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError> {
        process_spec(integration, request, io).map(LaunchSpec::Process)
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
        let observed_at = io
            .environment
            .now()
            .to_rfc3339_opts(SecondsFormat::Secs, false);
        match AppServer::run(executable(integration)?, io, |server| {
            server.call(RATE_LIMITS, None)
        }) {
            Ok(result) => Ok(Some(parse_rate_limits(&result, observed_at))),
            Err(AdapterError::Timeout(detail)) => {
                let mut unknown = snapshot(observed_at);
                unknown.warnings.push(format!("{detail}: {UNKNOWN_QUOTA}"));
                Ok(Some(unknown))
            }
            Err(error) => Err(error),
        }
    }

    fn metadata(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        transcript::session_metadata(run, io)
    }

    fn classify_result(
        &self,
        outcome: &WorkerOutcome,
        metadata: Option<&SessionMetadata>,
        _report: Option<&str>,
    ) -> Option<WorkerOutcome> {
        quota_failure(outcome, metadata)
    }

    fn final_report(
        &self,
        run: &ObservedRun,
        io: &ProviderIo,
    ) -> Result<Option<String>, AdapterError> {
        transcript::final_report(run, io)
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

    fn npm_shim(&self) -> Option<NpmShim> {
        Some(NpmShim::Node(r"@openai\codex\bin\codex.js"))
    }
}
