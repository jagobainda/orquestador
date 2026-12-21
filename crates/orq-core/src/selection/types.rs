use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Number, Value};

use crate::progress::is_pause_cut;
use crate::text::boolean_flag;
use crate::time::parse_utc_timestamp;

use super::{ExecutionMode, InstalledFamilies, RegisteredAuthorization};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(rename = "rol")]
    pub role: String,
    #[serde(rename = "categorias")]
    pub categories: Vec<String>,
    #[serde(rename = "complejidad")]
    pub complexity: Number,
    #[serde(rename = "criticidad")]
    pub criticality: String,
    #[serde(rename = "descripcion", default)]
    pub description: Option<String>,
    #[serde(rename = "duracion", default)]
    pub duration: Option<String>,
    #[serde(rename = "verificable", default, deserialize_with = "verifiable_flag")]
    pub verifiable: bool,
    #[serde(rename = "reversible", default, deserialize_with = "reversible_flag")]
    pub reversible: bool,
    #[serde(
        rename = "requiere_build",
        default,
        deserialize_with = "requires_build_flag"
    )]
    pub requires_build: bool,
    #[serde(
        rename = "requiere_red",
        default,
        deserialize_with = "requires_network_flag"
    )]
    pub requires_network: bool,
    #[serde(
        rename = "requiere_escritura_comandos",
        default,
        deserialize_with = "requires_command_write_flag"
    )]
    pub requires_command_write: bool,
    #[serde(
        rename = "sin_sandbox_autorizado",
        default,
        deserialize_with = "unsandboxed_authorized_flag"
    )]
    pub unsandboxed_authorized: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Capacity {
    #[serde(rename = "orquestador", default)]
    pub orchestrator: Option<Orchestrator>,
    #[serde(rename = "presupuestos", default, deserialize_with = "null_or_default")]
    pub budgets: BTreeMap<String, BudgetObservation>,
    #[serde(rename = "modelos", default, deserialize_with = "null_or_default")]
    pub models: BTreeMap<String, Value>,
    #[serde(rename = "en_vuelo", default, deserialize_with = "null_or_default")]
    pub in_flight: BTreeMap<String, u64>,
    #[serde(rename = "en_vuelo_presupuesto", default)]
    pub in_flight_by_budget: Option<BTreeMap<String, u64>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Orchestrator {
    #[serde(rename = "proveedor", default)]
    pub provider: Option<String>,
    #[serde(rename = "modelo", default)]
    pub model: Option<String>,
    #[serde(rename = "presupuestos", default, deserialize_with = "null_or_default")]
    pub budgets: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BudgetObservation {
    #[serde(rename = "restante_pct", default)]
    pub remaining_pct: Option<Number>,
    #[serde(rename = "bloqueado", default, deserialize_with = "blocked_flag")]
    pub blocked: bool,
    #[serde(rename = "hora", default, deserialize_with = "optional_date")]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(rename = "ventanas", default)]
    pub windows: Value,
}

pub(crate) fn null_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Option::deserialize(deserializer).map(Option::unwrap_or_default)
}

fn flag<'de, D: Deserializer<'de>>(deserializer: D, field: &str) -> Result<bool, D::Error> {
    boolean_flag(&Value::deserialize(deserializer)?, field).map_err(de::Error::custom)
}

fn verifiable_flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    flag(deserializer, "verificable")
}

fn reversible_flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    flag(deserializer, "reversible")
}

fn requires_build_flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    flag(deserializer, "requiere_build")
}

fn requires_network_flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    flag(deserializer, "requiere_red")
}

fn requires_command_write_flag<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    flag(deserializer, "requiere_escritura_comandos")
}

fn unsandboxed_authorized_flag<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    flag(deserializer, "sin_sandbox_autorizado")
}

fn blocked_flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    flag(deserializer, "bloqueado")
}

pub(super) fn optional_date<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<DateTime<Utc>>, D::Error> {
    Option::<String>::deserialize(deserializer)?
        .filter(|value| !value.is_empty())
        .map(|value| parse_utc_timestamp(&value).map_err(serde::de::Error::custom))
        .transpose()
}

pub type ModelKey = (String, String, String);

#[derive(Debug, Clone, Default)]
pub struct ModelState {
    pub authorized: HashSet<ModelKey>,
    pub banned: HashMap<ModelKey, String>,
}

impl ModelState {
    pub(super) fn ban_reason(&self, provider: &str, model: &str, version: &Value) -> Option<&str> {
        let key = |version: &str| (provider.to_owned(), model.to_owned(), version.to_owned());
        self.banned
            .get(&key(""))
            .filter(|reason| !reason.is_empty())
            .or_else(|| version_key(version).and_then(|version| self.banned.get(&key(version))))
            .map(String::as_str)
    }

    pub(super) fn is_authorized(&self, provider: &str, model: &str, version: &Value) -> bool {
        let registered = |version: &str| {
            self.authorized
                .contains(&(provider.to_owned(), model.to_owned(), version.to_owned()))
        };
        registered("") || version_key(version).is_some_and(registered)
    }
}

fn version_key(version: &Value) -> Option<&str> {
    version.as_str().or_else(|| version.is_null().then_some(""))
}

#[derive(Debug, Clone, Deserialize)]
pub struct FailedModel {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(rename = "causa")]
    pub cause: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Attempt {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    #[serde(rename = "estado", default)]
    pub state: String,
    #[serde(rename = "causa_fallo", default)]
    pub failure_cause: Option<String>,
    #[serde(rename = "metricas", default)]
    pub metrics: Value,
}

impl Attempt {
    pub fn is_pause_cut(&self) -> bool {
        is_pause_cut(
            &self.state,
            self.metrics.get("aviso").and_then(Value::as_str),
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SelectionOptions<'a> {
    pub authors: &'a [String],
    pub excluded: &'a [String],
    pub failure: Option<&'a FailedModel>,
    pub prior_explorations: Option<&'a [bool]>,
    pub attempts: &'a [Attempt],
    pub model_state: Option<&'a ModelState>,
    pub night_execution: Option<&'a str>,
    pub installed_families: Option<&'a InstalledFamilies>,
    pub authorizations: &'a [RegisteredAuthorization],
}

#[derive(Debug, Clone, Copy)]
pub struct ForcedChoice<'a> {
    pub reference: &'a str,
    pub reason: &'a str,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SelectionError {
    #[error("falta '{0}'")]
    MissingKey(String),
    #[error("criticidad desconocida: {0}")]
    UnknownCriticality(String),
    #[error("valor no válido para {0}")]
    InvalidValue(&'static str),
    #[error("causa desconocida: {cause}; usa una de {known}")]
    UnknownFailureCause { cause: String, known: String },
    #[error("{0}")]
    Rejected(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaState {
    #[default]
    Normal,
    #[serde(rename = "presion")]
    Pressure,
    #[serde(rename = "desconocido")]
    Unknown,
    #[serde(rename = "reserva")]
    Reserve,
    #[serde(rename = "agotado")]
    Exhausted,
}

impl QuotaState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Pressure => "presion",
            Self::Unknown => "desconocido",
            Self::Reserve => "reserva",
            Self::Exhausted => "agotado",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuotaAssessment {
    pub state: QuotaState,
    pub headroom: Option<f64>,
    pub details: Vec<String>,
    pub(super) headroom_by_budget: BTreeMap<String, f64>,
    pub(super) limitations: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    #[serde(rename = "alta")]
    High,
    #[serde(rename = "media")]
    Medium,
    #[serde(rename = "baja")]
    Low,
}

impl Confidence {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "alta",
            Self::Medium => "media",
            Self::Low => "baja",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelectedModel {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    pub alias: Value,
    pub version: Value,
    #[serde(rename = "esfuerzo")]
    pub effort: Option<String>,
    #[serde(rename = "adaptador")]
    pub adapter: String,
    #[serde(rename = "gama")]
    pub tier: Option<String>,
    #[serde(rename = "sin_sandbox")]
    pub unsandboxed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CandidateSummary {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(rename = "clase")]
    pub class: Option<u8>,
    #[serde(rename = "gama")]
    pub tier: Option<String>,
    #[serde(rename = "media")]
    pub mean: f64,
    #[serde(rename = "lcb")]
    pub lower_bound: f64,
    #[serde(rename = "n_eff")]
    pub effective_samples: f64,
    #[serde(rename = "tareas")]
    pub task_count: usize,
    #[serde(rename = "fiabilidad")]
    pub reliability: Option<f64>,
    #[serde(rename = "fallos_operativos")]
    pub operational_failures: usize,
    #[serde(rename = "excluido")]
    pub excluded: Option<String>,
    #[serde(rename = "limitaciones")]
    pub limitations: Vec<String>,
    #[serde(rename = "sin_sandbox")]
    pub unsandboxed: Option<bool>,
    #[serde(rename = "cuota")]
    pub quota: Option<QuotaState>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum CandidateOutput {
    Detailed(CandidateSummary),
    Excluded {
        #[serde(rename = "ref")]
        reference: String,
        #[serde(rename = "excluido")]
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuthorizationOption {
    pub id: &'static str,
    #[serde(rename = "etiqueta")]
    pub label: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingAuthorization {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    pub version: Value,
    #[serde(rename = "esfuerzo")]
    pub effort: Option<String>,
    #[serde(rename = "tarea_id")]
    pub task_id: Option<Value>,
    #[serde(rename = "proposito")]
    pub purpose: String,
    #[serde(rename = "pregunta_sugerida")]
    pub suggested_question: String,
    #[serde(rename = "opciones")]
    pub options: [AuthorizationOption; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelectionResult {
    #[serde(rename = "tarea")]
    pub task: Option<Value>,
    #[serde(rename = "modo", skip_serializing_if = "ExecutionMode::is_normal")]
    pub mode: ExecutionMode,
    #[serde(rename = "accion")]
    pub action: String,
    #[serde(rename = "elegido")]
    pub chosen: Option<SelectedModel>,
    #[serde(rename = "exploracion")]
    pub exploration: bool,
    #[serde(rename = "confianza")]
    pub confidence: Option<Confidence>,
    #[serde(rename = "requiere_autorizacion_usuario")]
    pub requires_user_authorization: bool,
    #[serde(rename = "autorizacion_pendiente")]
    pub pending_authorization: Option<PendingAuthorization>,
    #[serde(
        rename = "requiere_confirmacion_lanzamiento",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub requires_launch_confirmation: bool,
    #[serde(rename = "autorizacion_id", skip_serializing_if = "Option::is_none")]
    pub authorization_id: Option<i64>,
    #[serde(rename = "motivo")]
    pub reason: String,
    #[serde(rename = "limitaciones")]
    pub limitations: Vec<String>,
    #[serde(rename = "candidatos")]
    pub candidates: Vec<CandidateOutput>,
    #[serde(rename = "explicacion")]
    pub explanation: String,
    #[serde(rename = "avisos", skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(rename = "seleccion_id", skip_serializing_if = "Option::is_none")]
    pub selection_id: Option<i64>,
}

impl SelectionResult {
    pub fn compact_candidates(&mut self) {
        self.candidates = std::mem::take(&mut self.candidates)
            .into_iter()
            .map(|candidate| match candidate {
                CandidateOutput::Detailed(CandidateSummary {
                    reference,
                    excluded: Some(reason),
                    ..
                }) => CandidateOutput::Excluded { reference, reason },
                candidate => candidate,
            })
            .collect();
        self.candidates
            .sort_by_key(|candidate| matches!(candidate, CandidateOutput::Excluded { .. }));
    }

    pub fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        if !warnings.is_empty() {
            self.explanation.push_str("\nAviso: ");
            self.explanation.push_str(&warnings.join("; "));
            self.warnings = warnings;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PendingModel {
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    pub version: Value,
    #[serde(rename = "gama")]
    pub tier: Option<String>,
    #[serde(rename = "esfuerzo")]
    pub effort: Option<String>,
    #[serde(rename = "cuota")]
    pub quota: QuotaState,
    #[serde(rename = "presupuestos")]
    pub budgets: Vec<String>,
}
