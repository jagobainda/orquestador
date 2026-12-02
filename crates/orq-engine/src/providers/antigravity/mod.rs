pub mod transcript;

#[cfg(test)]
mod provider_contract_antigravity;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::SecondsFormat;
use orq_core::config::Integration;
use orq_core::provider::{
    IntegrationDescriptor, IntegrationKind, ProviderDescriptor, ProviderFeature,
};
use orq_core::rounding::round_half_even;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::{
    AdapterError, Availability, CatalogModel, CommandRequest, LaunchRequest, LaunchSpec,
    ObservedEvent, ObservedRun, ProbeRequest, ProcessSpec, ProviderAdapter, ProviderIo,
    ProviderResource, QuotaSnapshot, SessionMetadata, StdinKind, TranscriptContext,
    TranscriptRecord, TranscriptSource, WorkerExit, WorkerOutcome, decode_trimmed, probe_version,
};

pub struct Adapter;

const QUOTA_SOURCE: &str = "antigravity-usage";
const QUOTA_ARGS: [&str; 4] = ["-p", "/usage", "--output-format", "json"];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
const DETAIL_CHARS: usize = 300;
const UNKNOWN_QUOTA: &str = "tratar la cuota como desconocida, no como libre";
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
const REVIEWER: (&str, &[u8]) = (
    "agy-revisor.json",
    include_bytes!("resources/agy-revisor.json"),
);
const WORKER: (&str, &[u8]) = (
    "agy-trabajador.json",
    include_bytes!("resources/agy-trabajador.json"),
);

static MODEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$").unwrap());
static EFFORT_SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-(low|medium|high|xhigh|max)$").unwrap());
static EFFORT_LABEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+\((Low|Medium|High|XHigh|Max)\)$").unwrap());
static QUOTA_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(individual quota reached|quota\b.*(reached|exceeded|exhausted)|rate.?limit)")
        .unwrap()
});
static PERMISSION_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(required the ["']?\w+["']? permission|permission denied)"#).unwrap()
});
static NOT_SLUG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());

static DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "antigravity",
    name: "Antigravity",
    color: "#2F7D4F",
    icon: "△",
    integrations: &[IntegrationDescriptor {
        id: "antigravity-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["agy"],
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

fn executable(integration: &Integration) -> Result<String, AdapterError> {
    integration.ejecutable.clone().ok_or_else(|| {
        AdapterError::InvalidRequest(format!(
            "la integración {} no declara 'ejecutable'",
            integration.adaptador
        ))
    })
}

fn utf8(path: &Path) -> Result<String, AdapterError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| AdapterError::InvalidRequest("ruta no UTF-8".into()))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

fn python_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        other => other.to_string(),
    }
}

fn resource(request: &LaunchRequest, (file, bytes): (&str, &'static [u8])) -> ProviderResource {
    ProviderResource {
        path: request
            .resources_dir
            .join(env!("CARGO_PKG_VERSION"))
            .join(DESCRIPTOR.id)
            .join(file),
        bytes,
    }
}

fn dedup_key(path: &Path) -> String {
    let normalized: PathBuf = path.components().collect();
    let text = normalized.to_string_lossy();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

fn process_spec(
    integration: &Integration,
    request: &LaunchRequest,
    io: &ProviderIo,
) -> Result<ProcessSpec, AdapterError> {
    let skills = io
        .environment
        .home()
        .ok_or_else(|| {
            AdapterError::Unavailable("no se puede determinar el directorio personal".into())
        })?
        .join(".claude")
        .join("skills");
    let mut args = [
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--model",
    ]
    .map(String::from)
    .to_vec();
    args.push(request.model.clone());
    if let Some(effort) = request.effort.as_ref().filter(|effort| !effort.is_empty()) {
        args.extend(["--effort".into(), effort.clone()]);
    }
    let mut resources = Vec::new();
    if request.read_only {
        resources.push(resource(request, REVIEWER));
    } else if request.unsandboxed_authorized {
        args.push("--dangerously-skip-permissions".into());
    } else {
        args.extend(["--mode", "accept-edits", "--sandbox"].map(String::from));
        resources.push(resource(request, WORKER));
    }
    for settings in &resources {
        args.extend(["--settings".into(), utf8(&settings.path)?]);
    }
    args.push("--disable-slash-commands".into());
    let mut seen = HashSet::new();
    for dir in request
        .scratch
        .iter()
        .chain([&skills])
        .chain(&request.extra_dirs)
    {
        if !dir.as_os_str().is_empty() && seen.insert(dedup_key(dir)) {
            args.extend(["--add-dir".into(), utf8(dir)?]);
        }
    }
    Ok(ProcessSpec {
        executable: executable(integration)?,
        args,
        env: Vec::new(),
        stdin: StdinKind::StreamJson,
        brief_by_file: false,
        resources,
    })
}

fn stream_input(brief: &str) -> Vec<u8> {
    format!(
        "{{\"event\": \"user\", \"message\": {{\"content\": {}}}}}\n",
        Value::from(brief)
    )
    .into_bytes()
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

fn slug(name: &str) -> String {
    let lower = name.to_lowercase();
    let slug = NOT_SLUG.replace_all(&lower, "-");
    match slug.trim_matches('-') {
        "" => DESCRIPTOR.id.into(),
        slug => slug.into(),
    }
}

fn window_minutes(window: &Value) -> Value {
    match window.as_str() {
        Some("5h") => json!(300),
        Some("weekly") => json!(10080),
        _ => Value::Null,
    }
}

fn meter(name: &Value, limit_id: &str, bucket: &Value) -> Option<Map<String, Value>> {
    let fraction = bucket["remaining_fraction"].as_f64()?;
    let remaining = round_half_even(fraction.clamp(0.0, 1.0) * 100.0, 1);
    let window = &bucket["window"];
    let id = if truthy(&bucket["id"]) {
        bucket["id"].clone()
    } else if truthy(window) {
        json!(format!("{limit_id}:{}", python_text(window)))
    } else {
        json!(format!("{limit_id}:ventana"))
    };
    let meter = json!({
        "id": id,
        "limit_id": limit_id,
        "nombre": if truthy(name) { name.clone() } else { Value::Null },
        "duracion_min": window_minutes(window),
        "consumido_pct": round_half_even(100.0 - remaining, 1),
        "restante_pct": remaining,
        "reset": bucket["reset_time"],
        "bloqueado": remaining <= 0.0,
    });
    meter.as_object().cloned()
}

fn parse_usage(stdout: &str, observed_at: String) -> QuotaSnapshot {
    let mut snapshot = snapshot(observed_at);
    let envelope = transcript::json_lines(stdout.as_bytes())
        .into_iter()
        .rfind(|entry| {
            entry.as_object().is_some_and(|fields| {
                fields.contains_key("command") || fields.contains_key("status")
            })
        });
    let Some(envelope) = envelope else {
        snapshot.warnings.push(format!(
            "sin respuesta JSON de agy -p /usage: {UNKNOWN_QUOTA}"
        ));
        return snapshot;
    };
    if envelope["status"] != "SUCCESS" {
        snapshot.warnings.push(format!(
            "agy -p /usage devolvió status={}: cuota desconocida",
            python_text(&envelope["status"])
        ));
        return snapshot;
    }
    let command = &envelope["command"];
    let groups = if command["name"] == "usage" {
        &command["data"]["groups"]
    } else {
        &Value::Null
    };
    if !truthy(groups) {
        snapshot
            .warnings
            .push("sin grupos de cuota en agy -p /usage: no prueba capacidad ilimitada".into());
        return snapshot;
    }
    for group in groups.as_array().into_iter().flatten() {
        let name = &group["name"];
        let limit_id = slug(name.as_str().unwrap_or_default());
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            snapshot.meters.extend(meter(name, &limit_id, bucket));
        }
    }
    if snapshot.meters.is_empty() {
        snapshot.warnings.push(
            "respuesta de uso de Antigravity sin ventanas reconocibles: cuota desconocida".into(),
        );
    }
    snapshot
}

fn parse_models(stdout: &str) -> Vec<CatalogModel> {
    let mut models: Vec<CatalogModel> = Vec::new();
    for line in stdout.lines() {
        let Some((slug, label)) = line.split_once('\t') else {
            continue;
        };
        let (slug, label) = (slug.trim(), label.trim());
        if !MODEL.is_match(slug) {
            continue;
        }
        let (base, effort, name) = match EFFORT_SUFFIX.captures(slug) {
            Some(suffix) => {
                let base = &slug[..suffix.get(0).map_or(slug.len(), |found| found.start())];
                let name = EFFORT_LABEL.replace(label, "");
                let name = match name.trim() {
                    "" => base,
                    name => name,
                }
                .to_owned();
                (base, suffix.get(1).map(|effort| effort.as_str()), name)
            }
            None => (
                slug,
                None,
                if label.is_empty() { slug } else { label }.to_owned(),
            ),
        };
        let index = match models.iter().position(|model| model.id == base) {
            Some(index) => index,
            None => {
                models.push(CatalogModel {
                    id: base.into(),
                    name,
                    efforts: Vec::new(),
                    is_default: None,
                    default_effort: None,
                });
                models.len() - 1
            }
        };
        let efforts = &mut models[index].efforts;
        if let Some(effort) = effort.filter(|effort| !efforts.iter().any(|known| known == effort)) {
            efforts.push(effort.into());
        }
    }
    for model in &mut models {
        model
            .efforts
            .sort_by_key(|effort| EFFORTS.iter().position(|known| known == effort));
    }
    models
}

fn classify(
    outcome: &WorkerOutcome,
    metadata: Option<&SessionMetadata>,
    report: Option<&str>,
) -> Option<WorkerOutcome> {
    if matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado) {
        return None;
    }
    let field = |key: &str| {
        metadata
            .and_then(|metadata| metadata.0.get(key))
            .unwrap_or(&Value::Null)
    };
    let error = Some(field("error"))
        .filter(|error| truthy(error))
        .map(python_text)
        .unwrap_or_default();
    let failed = |cause: Option<&str>| {
        Some(WorkerOutcome {
            state: WorkerExit::Fallido,
            cause: cause.map(str::to_owned),
        })
    };
    if !error.is_empty() && QUOTA_ERROR.is_match(&error) {
        failed(Some("cuota"))
    } else if !error.is_empty() && PERMISSION_ERROR.is_match(&error)
        || truthy(field("acciones_denegadas")) && report.is_none_or(str::is_empty)
    {
        failed(Some("permisos"))
    } else if field("estado_resultado") == "ERROR" && outcome.state == WorkerExit::Terminado {
        failed(None)
    } else {
        None
    }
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
        let output = io.commands.run(&CommandRequest {
            executable: executable(integration)?,
            args: vec!["models".into()],
            stdin: None,
            timeout: COMMAND_TIMEOUT,
        })?;
        if output.exit_code != Some(0) {
            let code = output
                .exit_code
                .map_or_else(|| "None".into(), |code| code.to_string());
            let detail: String = decode_trimmed(&output.stderr)
                .chars()
                .take(DETAIL_CHARS)
                .collect();
            return Err(AdapterError::Unavailable(format!(
                "agy models falló (rc {code}): {detail}"
            )));
        }
        Ok(Some(parse_models(&decode_trimmed(&output.stdout))))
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
            LaunchSpec::Process(_) => Ok(stream_input(brief)),
            LaunchSpec::Native(_) => Err(AdapterError::Unsupported),
        }
    }

    fn quota(
        &self,
        integration: &Integration,
        io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        let request = CommandRequest {
            executable: executable(integration)?,
            args: QUOTA_ARGS.map(String::from).to_vec(),
            stdin: None,
            timeout: COMMAND_TIMEOUT,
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
            Err(AdapterError::Timeout(detail)) => {
                let mut snapshot = snapshot(observed_at);
                snapshot
                    .warnings
                    .push(format!("agy -p /usage: {detail}; {UNKNOWN_QUOTA}"));
                Ok(Some(snapshot))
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
        report: Option<&str>,
    ) -> Option<WorkerOutcome> {
        classify(outcome, metadata, report)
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
        let mut sources = transcript::sources(run);
        sources.extend(transcript::conversation_source(run, io));
        Ok(sources)
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError> {
        Ok(transcript::normalize(record, context))
    }
}
