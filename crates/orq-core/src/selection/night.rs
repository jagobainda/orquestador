use serde::Serialize;
use serde_json::Value;

use crate::config::Policy;

use super::ModelState;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub enum ExecutionMode {
    #[default]
    #[serde(rename = "normal")]
    Normal,
    #[serde(rename = "noche")]
    Night,
}

impl ExecutionMode {
    pub const NAMES: [&str; 2] = ["normal", "noche"];

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "normal" => Some(Self::Normal),
            "noche" => Some(Self::Night),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Night => "noche",
        }
    }

    pub fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

pub struct NightCandidate<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub family: &'a Value,
    pub version: &'a Value,
}

pub fn night_mode_reason(
    policy: &Policy,
    state: &ModelState,
    candidate: &NightCandidate<'_>,
) -> Option<String> {
    if let Some(family) = candidate
        .family
        .as_str()
        .filter(|_| policy.requires_launch_confirmation(candidate.family))
    {
        return Some(format!(
            "la familia {family} requiere confirmación del usuario en cada lanzamiento"
        ));
    }
    (!state.is_authorized(candidate.provider, candidate.model, candidate.version)).then(|| {
        format!(
            "{}/{} no está autorizado ni probado",
            candidate.provider, candidate.model
        )
    })
}

pub fn night_mode_rejection(execution: &str, reason: &str) -> String {
    format!("la ejecución {execution} está en modo noche: {reason}")
}
