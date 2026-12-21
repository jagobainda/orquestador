use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use orq_core::config::Integration;
use orq_core::event::{Event, EventBody, TimestampSource};
use orq_core::projection::WorkerRole;
use orq_core::provider::ProviderDescriptor;
use orq_core::text::{has_content, value_text};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::store::paths::SKILL_HOMES;

pub mod antigravity;
pub mod claude;
pub mod codex;
#[cfg(test)]
pub mod contract;
pub mod generic;
mod io;
pub mod kimi;
mod registry;
pub mod simulated;

pub use io::{
    CommandOutput, CommandRequest, CommandRunner, Environment, FileReader, HttpRequest,
    LoopbackHttp, ProcessSession, ProviderIo, SessionRequest, SystemEnvironment, SystemFiles,
    UreqLoopback,
};
pub use registry::{Registry, RegistryError};

pub static REGISTRY: Registry<'static> = Registry::new(&[
    &claude::Adapter,
    &codex::Adapter,
    &kimi::Adapter,
    &antigravity::Adapter,
    &simulated::Adapter,
]);

pub const METER_DIAGNOSTIC: &str = "objeto con 'scope' (Claude) o 'limit_id' (Codex/Kimi/Antigravity), o vacío para lectura manual";
pub const QUOTA_CAUSE: &str = "cuota";
pub(crate) const UNSTARTED_WINDOW: &str = "sin_empezar";

const VERSION_TIMEOUT: Duration = Duration::from_secs(20);
const VERSION_DETAIL_CHARS: usize = 300;
const STDERR_LIMIT: u64 = 64 << 20;
pub const RECORD_LIMIT: usize = 16 << 20;

static QUOTA_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(individual quota reached|quota\b.*(reached|exceeded|exhausted)|rate.?limit|usage[ _]limit|RESOURCE_EXHAUSTED|\b429\b)")
        .unwrap()
});
static RELATIVE_RESET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bresets?\s+in\s+(?:(\d+)h)?\s*(?:(\d+)m)?\s*(?:(\d+)s)?\b").unwrap()
});

pub trait ProviderAdapter: Send + Sync {
    fn descriptor(&self) -> &'static ProviderDescriptor;

    fn probe(
        &self,
        integration: &Integration,
        request: &ProbeRequest,
        io: &ProviderIo,
    ) -> Result<Availability, AdapterError>;

    fn catalog(
        &self,
        _integration: &Integration,
        _io: &ProviderIo,
    ) -> Result<Option<Vec<CatalogModel>>, AdapterError> {
        Ok(None)
    }

    fn command(
        &self,
        integration: &Integration,
        request: &LaunchRequest,
        io: &ProviderIo,
    ) -> Result<LaunchSpec, AdapterError>;

    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError>;

    fn quota(
        &self,
        _integration: &Integration,
        _io: &ProviderIo,
    ) -> Result<Option<QuotaSnapshot>, AdapterError> {
        Ok(None)
    }

    fn annotate_quota_window(&self, _window: &mut Map<String, Value>) {}

    fn metadata(
        &self,
        _run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Option<SessionMetadata>, AdapterError> {
        Ok(None)
    }

    fn classify_result(
        &self,
        _outcome: &WorkerOutcome,
        _metadata: Option<&SessionMetadata>,
        _report: Option<&str>,
    ) -> Option<WorkerOutcome> {
        None
    }

    fn final_report(
        &self,
        _run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Option<String>, AdapterError> {
        Ok(None)
    }

    fn transcript_sources(
        &self,
        _run: &ObservedRun,
        _io: &ProviderIo,
    ) -> Result<Vec<TranscriptSource>, AdapterError> {
        Ok(Vec::new())
    }

    fn normalize(
        &self,
        record: &TranscriptRecord,
        context: &mut TranscriptContext,
    ) -> Result<Vec<ObservedEvent>, AdapterError>;

    fn npm_shim(&self) -> Option<NpmShim> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdapterError {
    #[error("operación no admitida por el adaptador")]
    Unsupported,
    #[error("adaptador aún no implementado")]
    NotImplemented,
    #[error("{0}")]
    InvalidRequest(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Protocol(String),
    #[error("{0}")]
    Timeout(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeRequest {
    pub orchestrator: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Availability {
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Option<String>>,
    #[serde(rename = "detalle", skip_serializing_if = "Option::is_none")]
    pub detail: Option<Option<String>>,
}

impl Availability {
    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            ok: Some(false),
            version: None,
            detail: Some(Some(detail.into())),
        }
    }
}

pub fn probe_version(
    integration: &Integration,
    io: &ProviderIo,
) -> Result<Availability, AdapterError> {
    let request = CommandRequest {
        executable: executable(integration)?,
        args: vec!["--version".into()],
        timeout: VERSION_TIMEOUT,
        ..CommandRequest::default()
    };
    Ok(match io.commands.run(&request) {
        Err(error) => Availability::failed(error.to_string()),
        Ok(output) => {
            let ok = output.exit_code == Some(0);
            let stdout = decode_trimmed(&output.stdout);
            Availability {
                ok: Some(ok),
                version: Some(
                    (!stdout.is_empty())
                        .then(|| stdout.split(['\r', '\n']).next().unwrap_or_default().into()),
                ),
                detail: Some((!ok).then(|| {
                    decode_trimmed(&output.stderr)
                        .chars()
                        .take(VERSION_DETAIL_CHARS)
                        .collect()
                })),
            }
        }
    })
}

pub fn decode_trimmed(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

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

fn dedup_key(path: &Path) -> String {
    let normalized: PathBuf = path.components().collect();
    let text = normalized.to_string_lossy();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    }
}

fn skill_dirs(io: &ProviderIo) -> Vec<PathBuf> {
    let Some(home) = io.environment.home() else {
        return Vec::new();
    };
    SKILL_HOMES
        .iter()
        .map(|root| home.join(root).join("skills"))
        .filter(|dir| io.files.is_dir(dir))
        .collect()
}

fn append_add_dirs(
    args: &mut Vec<String>,
    scratch: Option<&PathBuf>,
    skill_dirs: &[PathBuf],
    extra_dirs: &[PathBuf],
) -> Result<(), AdapterError> {
    let mut seen = HashSet::new();
    for dir in scratch.into_iter().chain(skill_dirs).chain(extra_dirs) {
        if !dir.as_os_str().is_empty() && seen.insert(dedup_key(dir)) {
            args.extend(["--add-dir".into(), utf8(dir)?]);
        }
    }
    Ok(())
}

#[derive(Default)]
struct TokenCounts {
    input: Option<u64>,
    output: Option<u64>,
    thinking: Option<u64>,
    cache_read: Option<u64>,
}

impl TokenCounts {
    fn add(slot: &mut Option<u64>, value: Option<u64>) {
        if let Some(value) = value {
            *slot = Some(slot.unwrap_or(0).saturating_add(value));
        }
    }

    fn into_map(self) -> Option<Map<String, Value>> {
        let mut map = Map::new();
        if let Some(value) = self.input {
            map.insert("entrada".into(), value.into());
        }
        if let Some(value) = self.output {
            map.insert("salida".into(), value.into());
        }
        if let Some(value) = self.thinking {
            map.insert("pensamiento".into(), value.into());
        }
        if let Some(value) = self.cache_read {
            map.insert("cache_leida".into(), value.into());
        }
        if self.input.is_some() || self.output.is_some() {
            let total = self
                .input
                .unwrap_or(0)
                .saturating_add(self.output.unwrap_or(0));
            map.insert("total".into(), total.into());
        }
        (!map.is_empty()).then_some(map)
    }
}

fn json_lines(text: &str) -> impl DoubleEndedIterator<Item = Value> + '_ {
    text.lines()
        .filter(|line| line.len() <= RECORD_LIMIT)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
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

fn summary(input: &Value) -> String {
    let only = input
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.values().next());
    match only.unwrap_or(input) {
        Value::String(text) => text.clone(),
        _ => input.to_string(),
    }
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn error_text(metadata: Option<&SessionMetadata>) -> Option<String> {
    metadata
        .and_then(|metadata| metadata.0.get("error"))
        .filter(|error| has_content(error))
        .map(|error| value_text(error).into_owned())
}

pub fn is_quota_error(text: &str) -> bool {
    QUOTA_ERROR.is_match(text)
}

pub fn quota_reset(error: &str, finished: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let parts = RELATIVE_RESET.captures(error)?;
    let mut seconds = None;
    for (index, unit) in [(1, 3600), (2, 60), (3, 1)] {
        if let Some(amount) = parts.get(index) {
            let part = amount.as_str().parse::<i64>().ok()?.checked_mul(unit)?;
            seconds = Some(seconds.unwrap_or(0i64).checked_add(part)?);
        }
    }
    finished.checked_add_signed(TimeDelta::try_seconds(seconds?)?)
}

fn quota_failure(
    outcome: &WorkerOutcome,
    metadata: Option<&SessionMetadata>,
) -> Option<WorkerOutcome> {
    if matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado) {
        return None;
    }
    error_text(metadata)
        .filter(|error| is_quota_error(error))
        .map(|_| WorkerOutcome {
            state: WorkerExit::Fallido,
            cause: Some(QUOTA_CAUSE.into()),
        })
}

fn last_stderr_line<T>(
    run: &ObservedRun,
    io: &ProviderIo,
    pick: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    let bytes = io.files.read(&run.stderr, STDERR_LIMIT).ok()?;
    String::from_utf8_lossy(&bytes)
        .lines()
        .rev()
        .find_map(|line| pick(line.trim()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogModel {
    pub id: String,
    #[serde(rename = "nombre")]
    pub name: String,
    #[serde(rename = "esfuerzos")]
    pub efforts: Vec<String>,
    #[serde(
        rename = "predeterminado",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub is_default: Option<bool>,
    #[serde(
        rename = "esfuerzo_predeterminado",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub model: String,
    pub alias: Option<String>,
    pub effort: Option<String>,
    pub role: WorkerRole,
    pub orchestrator: Option<String>,
    pub read_only: bool,
    pub unsandboxed_authorized: bool,
    pub project: PathBuf,
    pub scratch: Option<PathBuf>,
    pub extra_dirs: Vec<PathBuf>,
    pub report: Option<PathBuf>,
    pub brief_ref: Option<PathBuf>,
    pub briefs: Vec<Brief>,
    pub resources_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brief {
    File(PathBuf),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchSpec {
    Native(NativeSpec),
    Process(ProcessSpec),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeSpec {
    #[serde(rename = "herramienta")]
    pub tool: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(rename = "nota")]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    pub executable: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub stdin: StdinKind,
    pub brief_by_file: bool,
    pub resources: Vec<ProviderResource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResource {
    pub path: PathBuf,
    pub bytes: &'static [u8],
}

impl ProviderResource {
    pub fn is_inside(&self, dir: &Path) -> bool {
        self.path.strip_prefix(dir).is_ok_and(|relative| {
            relative.components().next().is_some()
                && relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NpmShim {
    Native(&'static str),
    Node(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdinKind {
    Brief,
    StreamJson,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "fuente")]
    pub source: String,
    #[serde(rename = "hora")]
    pub observed_at: String,
    #[serde(rename = "medidores")]
    pub meters: Vec<Map<String, Value>>,
    #[serde(rename = "avisos")]
    pub warnings: Vec<String>,
    #[serde(rename = "uso_extra", default, skip_serializing_if = "Option::is_none")]
    pub extra_usage: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionMetadata(pub Map<String, Value>);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerExit {
    Terminado,
    Fallido,
    Timeout,
    Cancelado,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerOutcome {
    pub state: WorkerExit,
    pub cause: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedRun {
    pub integration: String,
    pub session_id: Option<String>,
    pub cwd: PathBuf,
    pub started_at: DateTime<Utc>,
    pub stdout: PathBuf,
    pub stderr: PathBuf,
    pub report: Option<PathBuf>,
    pub outcome: Option<WorkerOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptSource {
    pub identity: String,
    pub priority: u8,
    pub location: TranscriptLocation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptLocation {
    OwnedLog(PathBuf),
    ExternalJsonl(PathBuf),
    VendorLookup(PathBuf),
}

impl TranscriptLocation {
    pub fn path(&self) -> &Path {
        match self {
            Self::OwnedLog(path) | Self::ExternalJsonl(path) | Self::VendorLookup(path) => path,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptRecord {
    pub source: String,
    pub offset: u64,
    pub payload: RecordPayload,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecordPayload {
    Json(Value),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptContext {
    pub run_id: Uuid,
    pub agent_id: String,
    pub parent_agent_id: Option<String>,
    pub role: Option<WorkerRole>,
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub received_at: DateTime<Utc>,
    pub correlation: HashMap<String, String>,
    pub consoles: HashMap<String, String>,
    pub held: Vec<ObservedEvent>,
}

impl TranscriptContext {
    pub fn event(&self, id: String, timestamp: Option<DateTime<Utc>>, body: EventBody) -> Event {
        Event {
            id,
            run_id: self.run_id,
            agent_id: self.agent_id.clone(),
            parent_agent_id: self.parent_agent_id.clone(),
            role: self.role,
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            timestamp: timestamp.unwrap_or(self.received_at),
            received_at: self.received_at,
            timestamp_source: if timestamp.is_some() {
                TimestampSource::Provider
            } else {
                TimestampSource::Received
            },
            body,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ObservedEvent {
    pub dedup_key: String,
    pub event: Event,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn provider_contract_registered_adapters_share_the_common_checks() {
        for adapter in REGISTRY.adapters() {
            contract::assert_registered(&REGISTRY, *adapter);
            contract::assert_configurable(&REGISTRY, *adapter);
            contract::assert_unsupported_paths(*adapter);
        }
    }

    #[test]
    fn provider_contract_registry_resolves_every_known_integration_once() {
        let mut seen = HashSet::new();
        for descriptor in REGISTRY.descriptors() {
            for integration in descriptor.integrations {
                assert!(seen.insert(integration.id), "{}", integration.id);
            }
        }
        for id in [
            "claude-agent",
            "claude-cli",
            "codex-cli",
            "kimi-cli",
            "antigravity-cli",
            "simulado",
        ] {
            assert!(REGISTRY.find(id).is_some(), "{id}");
        }
        assert!(REGISTRY.find("desconocido").is_none());
    }

    #[test]
    fn provider_contract_npm_shims_are_declared_by_their_adapters() {
        let shims: Vec<_> = REGISTRY
            .adapters()
            .iter()
            .filter_map(|adapter| Some((adapter.descriptor().id, adapter.npm_shim()?)))
            .collect();
        assert_eq!(
            shims,
            [
                (
                    "claude",
                    NpmShim::Native(r"@anthropic-ai\claude-code\bin\claude.exe")
                ),
                ("codex", NpmShim::Node(r"@openai\codex\bin\codex.js")),
                (
                    "kimi",
                    NpmShim::Node(r"@moonshot-ai\kimi-code\dist\main.mjs")
                ),
            ]
        );
    }

    #[test]
    fn json_lines_skip_records_over_the_contract_limit() {
        let record = |length: usize| format!("{{\"t\":\"{}\"}}", "x".repeat(length - 8));
        let text = format!(
            "{}\n{}\r\n{{\"t\":1}}",
            record(RECORD_LIMIT + 1),
            record(RECORD_LIMIT)
        );
        let records: Vec<Value> = json_lines(&text).collect();
        assert_eq!(records.len(), 2);
        assert_eq!(
            records[0]["t"].as_str().map(str::len),
            Some(RECORD_LIMIT - 8)
        );
        assert_eq!(records[1], json!({"t": 1}));
    }

    #[test]
    fn provider_contract_quota_patterns_and_relative_resets_are_shared() {
        for text in [
            "Individual quota reached",
            "QUOTA for today was EXCEEDED",
            "Rate-limit hit",
            "You've hit your usage limit.",
            "codex_error_info: usage_limit_exceeded",
            "status RESOURCE_EXHAUSTED",
            "\"error_code\":429",
        ] {
            assert!(is_quota_error(text), "{text}");
        }
        for text in ["", "permission denied", "4290 tokens", "quota: 12 %"] {
            assert!(!is_quota_error(text), "{text}");
        }
        let finished = DateTime::parse_from_rfc3339("2026-12-13T10:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);
        let reset = |text: &str| quota_reset(text, finished).map(|time| time.to_rfc3339());
        assert_eq!(
            reset("Individual quota reached. Resets in 1h1m3s."),
            Some("2026-12-13T11:01:03+00:00".into())
        );
        assert_eq!(
            reset("resets in 45m"),
            Some("2026-12-13T10:45:00+00:00".into())
        );
        for text in [
            "try again at 10:35 PM",
            "Resets in soon",
            "Resets in 99999999999999999999h",
        ] {
            assert_eq!(reset(text), None, "{text}");
        }
    }
}
