use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use orq_core::config::{Integration, ValidationRegistry};
use orq_core::event::{Event, EventBody, TimestampSource};
use orq_core::projection::WorkerRole;
use orq_core::provider::{IntegrationKind, ProviderDescriptor};
use orq_core::python::{python_text, python_truth};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

#[cfg(test)]
pub mod contract;
pub mod generic;

macro_rules! register_providers {
    ($($module:ident),* $(,)?) => {
        $(pub mod $module;)*

        pub static REGISTRY: Registry<'static> = Registry::new(&[$(&$module::Adapter),*]);
    };
}

register_providers! {
    claude,
    codex,
    kimi,
    antigravity,
    simulated,
}

pub const METER_DIAGNOSTIC: &str = "objeto con 'scope' (Claude) o 'limit_id' (Codex/Kimi/Antigravity), o vacío para lectura manual";
pub const QUOTA_CAUSE: &str = "cuota";

const VERSION_TIMEOUT: Duration = Duration::from_secs(20);
const VERSION_DETAIL_CHARS: usize = 300;
const STDERR_LIMIT: u64 = 64 << 20;
const SKILL_ROOTS: [&str; 2] = [".claude", ".agents"];

static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{1,31}$").unwrap());
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9A-Fa-f]{6}$").unwrap());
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
}

#[derive(Clone, Copy)]
pub struct Registry<'a> {
    adapters: &'a [&'a dyn ProviderAdapter],
}

impl<'a> Registry<'a> {
    pub const fn new(adapters: &'a [&'a dyn ProviderAdapter]) -> Self {
        Self { adapters }
    }

    pub fn adapters(&self) -> &'a [&'a dyn ProviderAdapter] {
        self.adapters
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &'static ProviderDescriptor> + 'a {
        self.adapters.iter().map(|adapter| adapter.descriptor())
    }

    pub fn find(&self, integration_id: &str) -> Option<&'a dyn ProviderAdapter> {
        self.adapters.iter().copied().find(|adapter| {
            adapter
                .descriptor()
                .integrations
                .iter()
                .any(|integration| integration.id == integration_id)
        })
    }

    pub fn find_or_generic(&self, integration_id: &str) -> &'a dyn ProviderAdapter {
        self.find(integration_id).unwrap_or(&generic::Adapter)
    }

    pub fn provider_for<'i>(
        &self,
        integration_ids: impl IntoIterator<Item = &'i str>,
    ) -> Option<&'static ProviderDescriptor> {
        integration_ids
            .into_iter()
            .find_map(|id| self.find(id))
            .map(|adapter| adapter.descriptor())
    }

    pub fn validation(&self) -> ValidationRegistry<'static> {
        ValidationRegistry::new(
            self.descriptors(),
            self.descriptors()
                .flat_map(|descriptor| descriptor.integrations)
                .filter_map(|integration| integration.quota_source),
            METER_DIAGNOSTIC,
        )
    }

    pub fn validate(&self) -> Result<(), RegistryError> {
        let mut providers = HashSet::new();
        let mut integrations = HashSet::new();
        let mut quota_sources = HashMap::new();
        for descriptor in self.descriptors() {
            validate_presentation(descriptor)?;
            if !providers.insert(descriptor.id) {
                return Err(RegistryError(format!(
                    "proveedor '{}' duplicado",
                    descriptor.id
                )));
            }
            for integration in descriptor.integrations {
                if !ID.is_match(integration.id) {
                    return Err(RegistryError(format!(
                        "integración '{}': id no válido",
                        integration.id
                    )));
                }
                if !integrations.insert(integration.id) {
                    return Err(RegistryError(format!(
                        "integración '{}' duplicada",
                        integration.id
                    )));
                }
                if (integration.kind == IntegrationKind::Nativo)
                    != integration.executables.is_empty()
                {
                    return Err(RegistryError(format!(
                        "integración '{}': los ejecutables no corresponden a su tipo",
                        integration.id
                    )));
                }
                if let Some(source) = integration.quota_source {
                    let owner = quota_sources.entry(source).or_insert(descriptor.id);
                    if !ID.is_match(source) || *owner != descriptor.id {
                        return Err(RegistryError(format!(
                            "fuente de cuota '{source}' no válida o compartida entre proveedores"
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_presentation(descriptor: &ProviderDescriptor) -> Result<(), RegistryError> {
    let invalid = |field: &str| {
        Err(RegistryError(format!(
            "proveedor '{}': {field} no válido",
            descriptor.id
        )))
    };
    let icon_chars = descriptor.icon.chars().count();
    if !ID.is_match(descriptor.id) {
        invalid("id")
    } else if descriptor.name.trim().is_empty() {
        invalid("nombre")
    } else if !COLOR.is_match(descriptor.color) {
        invalid("color")
    } else if !(1..=2).contains(&icon_chars)
        || descriptor.icon.chars().any(|character| {
            character.is_control() || character.is_whitespace() || "<>&\"'".contains(character)
        })
    {
        invalid("icono")
    } else {
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct RegistryError(pub String);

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
        stdin: None,
        timeout: VERSION_TIMEOUT,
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
    SKILL_ROOTS
        .iter()
        .map(|root| home.join(root).join("skills"))
        .filter(|dir| dir.is_dir())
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
        .filter(|error| python_truth(error))
        .map(|error| python_text(error).into_owned())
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
pub enum StdinKind {
    Brief,
    StreamJson,
    Empty,
}

#[derive(Clone)]
pub struct ProviderIo {
    pub commands: Arc<dyn CommandRunner>,
    pub http: Arc<dyn LoopbackHttp>,
    pub files: Arc<dyn FileReader>,
    pub environment: Arc<dyn Environment>,
}

impl ProviderIo {
    pub fn system(commands: Arc<dyn CommandRunner>) -> Self {
        Self {
            commands,
            http: Arc::new(UreqLoopback),
            files: Arc::new(SystemFiles),
            environment: Arc::new(SystemEnvironment),
        }
    }
}

pub trait Environment: Send + Sync {
    fn var(&self, name: &str) -> Option<String>;
    fn home(&self) -> Option<PathBuf>;
    fn now(&self) -> DateTime<Utc>;
}

pub trait CommandRunner: Send + Sync {
    fn run(&self, request: &CommandRequest) -> Result<CommandOutput, AdapterError>;
    fn spawn(&self, request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError>;
}

pub trait ProcessSession: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<(), AdapterError>;
    fn read_line(&mut self, timeout: Duration) -> Result<Option<String>, AdapterError>;
    fn close(&mut self, grace: Duration);
}

pub trait LoopbackHttp: Send + Sync {
    fn get(&self, request: &HttpRequest) -> Result<Vec<u8>, AdapterError>;
}

pub trait FileReader: Send + Sync {
    fn read(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, AdapterError>;
    fn find(&self, root: &Path, pattern: &str, limit: usize) -> Result<Vec<PathBuf>, AdapterError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRequest {
    pub executable: String,
    pub args: Vec<String>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    pub executable: String,
    pub args: Vec<String>,
    pub stdin: bool,
    pub merge_stderr: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub port: u16,
    pub path: String,
    pub bearer: String,
    pub timeout: Duration,
}

pub struct SystemEnvironment;

impl Environment for SystemEnvironment {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn home(&self) -> Option<PathBuf> {
        #[cfg(windows)]
        let configured = std::env::var_os("USERPROFILE");
        #[cfg(not(windows))]
        let configured = std::env::var_os("HOME");
        configured
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct SystemFiles;

impl FileReader for SystemFiles {
    fn read(&self, path: &Path, max_bytes: u64) -> Result<Vec<u8>, AdapterError> {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(max_bytes).read_to_end(&mut bytes))
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?;
        Ok(bytes)
    }

    fn find(&self, root: &Path, pattern: &str, limit: usize) -> Result<Vec<PathBuf>, AdapterError> {
        let root = root
            .to_str()
            .ok_or_else(|| AdapterError::InvalidRequest("ruta no UTF-8".into()))?;
        let paths = glob::glob(&format!("{}/{pattern}", glob::Pattern::escape(root)))
            .map_err(|error| AdapterError::InvalidRequest(error.to_string()))?;
        Ok(paths.filter_map(Result::ok).take(limit).collect())
    }
}

pub struct UreqLoopback;

impl LoopbackHttp for UreqLoopback {
    fn get(&self, request: &HttpRequest) -> Result<Vec<u8>, AdapterError> {
        if !request.path.starts_with('/') {
            return Err(AdapterError::InvalidRequest(format!(
                "ruta HTTP local no válida: {}",
                request.path
            )));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(request.timeout))
            .build()
            .into();
        agent
            .get(format!("http://127.0.0.1:{}{}", request.port, request.path))
            .header("Authorization", format!("Bearer {}", request.bearer))
            .header("Accept", "application/json")
            .call()
            .and_then(|mut response| response.body_mut().read_to_vec())
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }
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
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use orq_core::provider::IntegrationDescriptor;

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
    fn provider_contract_registry_resolves_every_legacy_integration_once() {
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

    struct Described(&'static ProviderDescriptor);

    impl ProviderAdapter for Described {
        fn descriptor(&self) -> &'static ProviderDescriptor {
            self.0
        }

        fn probe(
            &self,
            _integration: &Integration,
            _request: &ProbeRequest,
            _io: &ProviderIo,
        ) -> Result<Availability, AdapterError> {
            Err(AdapterError::Unsupported)
        }

        fn command(
            &self,
            _integration: &Integration,
            _request: &LaunchRequest,
            _io: &ProviderIo,
        ) -> Result<LaunchSpec, AdapterError> {
            Err(AdapterError::Unsupported)
        }

        fn input(&self, _launch: &LaunchSpec, _brief: &str) -> Result<Vec<u8>, AdapterError> {
            Err(AdapterError::Unsupported)
        }

        fn normalize(
            &self,
            _record: &TranscriptRecord,
            _context: &mut TranscriptContext,
        ) -> Result<Vec<ObservedEvent>, AdapterError> {
            Ok(Vec::new())
        }
    }

    const CLI: IntegrationDescriptor = IntegrationDescriptor {
        id: "prueba-cli",
        kind: IntegrationKind::Cli,
        verified: true,
        executables: &["prueba"],
        features: &[],
        quota_source: Some("prueba-uso"),
        brief_by_file: false,
    };

    const VALID: ProviderDescriptor = ProviderDescriptor {
        id: "prueba",
        name: "Prueba",
        color: "#3B6C75",
        icon: "◇",
        integrations: &[CLI],
    };

    fn validate(descriptors: &[&'static ProviderDescriptor]) -> Result<(), RegistryError> {
        let adapters: Vec<Described> = descriptors.iter().copied().map(Described).collect();
        let adapters: Vec<&dyn ProviderAdapter> = adapters
            .iter()
            .map(|adapter| adapter as &dyn ProviderAdapter)
            .collect();
        Registry::new(&adapters).validate()
    }

    #[test]
    fn provider_contract_registry_rejects_invalid_descriptors() {
        static LOGO: ProviderDescriptor = ProviderDescriptor {
            icon: "<svg>",
            ..VALID
        };
        static COLOR: ProviderDescriptor = ProviderDescriptor {
            id: "color",
            color: "red",
            integrations: &[],
            ..VALID
        };
        static NATIVE_EXECUTABLE: ProviderDescriptor = ProviderDescriptor {
            integrations: &[IntegrationDescriptor {
                kind: IntegrationKind::Nativo,
                ..CLI
            }],
            ..VALID
        };
        static OTHER: ProviderDescriptor = ProviderDescriptor {
            id: "otro",
            integrations: &[IntegrationDescriptor {
                id: "otro-cli",
                ..CLI
            }],
            ..VALID
        };
        static SAME_INTEGRATION: ProviderDescriptor = ProviderDescriptor {
            id: "otro",
            integrations: &[IntegrationDescriptor {
                quota_source: None,
                ..CLI
            }],
            ..VALID
        };
        assert_eq!(validate(&[&VALID]), Ok(()));
        for (descriptors, error) in [
            (&[&LOGO][..], "proveedor 'prueba': icono no válido"),
            (&[&COLOR], "proveedor 'color': color no válido"),
            (
                &[&NATIVE_EXECUTABLE],
                "integración 'prueba-cli': los ejecutables no corresponden a su tipo",
            ),
            (&[&VALID, &VALID], "proveedor 'prueba' duplicado"),
            (
                &[&VALID, &SAME_INTEGRATION],
                "integración 'prueba-cli' duplicada",
            ),
            (
                &[&VALID, &OTHER],
                "fuente de cuota 'prueba-uso' no válida o compartida entre proveedores",
            ),
        ] {
            assert_eq!(validate(descriptors), Err(RegistryError(error.into())));
        }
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

    #[test]
    fn provider_contract_system_files_escape_the_root_and_bound_reads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("perfil [1]");
        let session = root.join("sessions").join("w").join("s-1");
        std::fs::create_dir_all(&session).unwrap();
        std::fs::write(session.join("wire.jsonl"), "0123456789").unwrap();
        let found = SystemFiles
            .find(&root, "sessions/*/s-1/wire.jsonl", 5)
            .unwrap();
        assert_eq!(found, [session.join("wire.jsonl")]);
        assert_eq!(SystemFiles.read(&found[0], 4).unwrap(), b"0123");
        assert!(matches!(
            SystemFiles.read(&root.join("ausente"), 4),
            Err(AdapterError::Unavailable(_))
        ));
    }

    #[test]
    fn provider_contract_loopback_http_sends_bearer_to_local_path_only() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"code\":0}\n")
                .unwrap();
            String::from_utf8(request).unwrap().to_lowercase()
        });
        let request = |path: &str| HttpRequest {
            port,
            path: path.into(),
            bearer: "secreto".into(),
            timeout: Duration::from_secs(5),
        };
        assert!(matches!(
            UreqLoopback.get(&request("@ejemplo.com/")),
            Err(AdapterError::InvalidRequest(_))
        ));
        assert_eq!(
            UreqLoopback.get(&request("/api/v1/models")).unwrap(),
            b"{\"code\":0}\n"
        );
        let received = server.join().unwrap();
        assert!(
            received.starts_with("get /api/v1/models http/1.1\r\n"),
            "{received}"
        );
        assert!(
            received.contains("\r\nauthorization: bearer secreto\r\n"),
            "{received}"
        );
        assert!(
            received.contains(&format!("\r\nhost: 127.0.0.1:{port}\r\n")),
            "{received}"
        );
    }
}
