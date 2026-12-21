use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};

use crate::provider::IntegrationKind;

pub type Object = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(rename = "version_esquema")]
    pub schema_version: Value,
    #[serde(rename = "presupuestos")]
    pub budgets: BTreeMap<String, Budget>,
    #[serde(rename = "proveedores")]
    pub providers: Vec<Provider>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(
        rename = "nombre",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<Value>,
    #[serde(rename = "fuente_cuota")]
    pub quota_source: String,
    #[serde(rename = "medidor")]
    pub meter: Object,
    #[serde(rename = "reserva_cierre_pct")]
    pub reserve_pct: Number,
    #[serde(rename = "umbral_presion_pct")]
    pub pressure_pct: Number,
    #[serde(rename = "perfil", default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(
        rename = "max_en_vuelo",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub max_in_flight: Option<u64>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    #[serde(rename = "nombre")]
    pub name: Value,
    #[serde(rename = "habilitado")]
    pub enabled: bool,
    #[serde(rename = "estado_verificacion")]
    pub verification_state: String,
    #[serde(
        rename = "verificacion",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub verification: Option<Value>,
    #[serde(rename = "integraciones")]
    pub integrations: Vec<Integration>,
    #[serde(rename = "orden_esfuerzos")]
    pub effort_order: Vec<String>,
    #[serde(rename = "concurrencia_max")]
    pub max_concurrency: u64,
    #[serde(rename = "timeouts_s")]
    pub timeouts_seconds: BTreeMap<String, u64>,
    #[serde(rename = "modelo_predeterminado")]
    pub default_model: Value,
    #[serde(rename = "modelos")]
    pub models: Vec<Model>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Integration {
    pub adaptador: String,
    pub tipo: IntegrationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ejecutable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solo_desde: Option<String>,
    pub escritura: bool,
    pub solo_lectura: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub esfuerzo_por_invocacion: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escritura_comandos: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red: Option<bool>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClaudeTier {
    Fable,
    Opus,
    Sonnet,
    Haiku,
}

impl ClaudeTier {
    pub(super) const NAMES: &[&str] = &["fable", "opus", "sonnet", "haiku"];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub alias: Option<Value>,
    #[serde(rename = "familia")]
    pub family: Value,
    #[serde(rename = "version")]
    pub version: Value,
    #[serde(rename = "gama")]
    pub tier: Option<String>,
    #[serde(rename = "habilitado")]
    pub enabled: bool,
    #[serde(rename = "esfuerzos")]
    pub efforts: Option<Vec<String>>,
    #[serde(rename = "esfuerzo")]
    pub effort: Option<String>,
    #[serde(
        rename = "esfuerzo_predeterminado",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_effort: Option<Value>,
    #[serde(rename = "presupuestos")]
    pub budgets: Vec<String>,
    #[serde(rename = "roles", default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<Vec<String>>,
    #[serde(rename = "hipotesis", default, skip_serializing_if = "Option::is_none")]
    pub hypotheses: Option<BTreeMap<String, String>>,
    #[serde(
        rename = "equivalente_claude",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub claude_tier: Option<ClaudeTier>,
    #[serde(flatten)]
    pub extra: Object,
}

pub const DEFAULT_LAUNCH_CONFIRMATION_FAMILIES: [&str; 3] =
    ["claude-fable", "gpt-astra", "gemini-carbon"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    #[serde(rename = "version_esquema")]
    pub schema_version: Value,
    #[serde(rename = "taxonomia")]
    pub taxonomy: BTreeMap<String, Vec<Value>>,
    #[serde(
        rename = "modelos_prohibidos",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub prohibited_models: Option<Vec<Prohibition>>,
    #[serde(
        rename = "familias_confirmacion_lanzamiento",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub launch_confirmation_families: Option<Vec<String>>,
    #[serde(rename = "reserva_orquestador_pct")]
    pub orchestrator_reserve_pct: Number,
    #[serde(
        rename = "reserva_libre_antes_reset_min",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub reserve_release_minutes: Option<Number>,
    #[serde(rename = "cuota_caducidad_min")]
    pub quota_expiry_minutes: Value,
    #[serde(rename = "seleccion")]
    pub selection: SelectionPolicy,
    #[serde(rename = "exploracion")]
    pub exploration: ExplorationPolicy,
    #[serde(rename = "escalado")]
    pub escalation: EscalationPolicy,
    #[serde(flatten)]
    pub extra: Object,
}

impl Policy {
    pub fn requires_launch_confirmation(&self, family: &Value) -> bool {
        family
            .as_str()
            .is_some_and(|family| self.confirmation_families().any(|item| item == family))
    }

    pub fn confirmation_families(&self) -> impl Iterator<Item = &str> {
        let explicit = self.launch_confirmation_families.as_deref();
        let defaults = explicit
            .is_none()
            .then_some(DEFAULT_LAUNCH_CONFIRMATION_FAMILIES.as_slice());
        explicit
            .into_iter()
            .flatten()
            .map(String::as_str)
            .chain(defaults.into_iter().flatten().copied())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prohibition {
    #[serde(rename = "patron")]
    pub pattern: String,
    #[serde(rename = "motivo")]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectionPolicy {
    #[serde(rename = "min_muestras")]
    pub min_samples: Object,
    #[serde(rename = "calidad_minima")]
    pub min_quality: Object,
    #[serde(rename = "margen_equivalencia")]
    pub equivalence_margin: Object,
    #[serde(rename = "gama_minima_sin_evidencia")]
    pub min_tier_without_evidence: BTreeMap<String, String>,
    #[serde(rename = "peso_fuente")]
    pub source_weights: Object,
    #[serde(
        rename = "semivida_dias",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub half_life_days: Option<Value>,
    #[serde(
        rename = "descuento_complejidad",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub complexity_discount: Option<Value>,
    #[serde(
        rename = "factor_contradiccion",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub contradiction_factor: Option<Value>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExplorationPolicy {
    #[serde(
        rename = "habilitada",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<Value>,
    #[serde(
        rename = "criticidades",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub criticalities: Option<Value>,
    #[serde(
        rename = "fraccion_max",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_fraction: Option<Value>,
    #[serde(
        rename = "requiere_verificable",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub require_verifiable: Option<Value>,
    #[serde(
        rename = "requiere_reversible",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub require_reversible: Option<Value>,
    #[serde(flatten)]
    pub extra: Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EscalationPolicy {
    #[serde(
        rename = "max_intentos_tarea",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_task_attempts: Option<Value>,
    #[serde(
        rename = "max_reintentos_mismo_modelo",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_same_model_retries: Option<Value>,
    #[serde(rename = "causas")]
    pub causes: Object,
    #[serde(flatten)]
    pub extra: Object,
}

fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}
