use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::config::{Config, DEFAULT_LAUNCH_CONFIRMATION_FAMILIES, Policy, find_model};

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

#[derive(Debug, Clone)]
pub struct InstalledFamilies {
    families: BTreeSet<String>,
    config: Option<Config>,
}

impl InstalledFamilies {
    pub fn new(installed: Option<(Config, &Policy)>) -> Self {
        match installed {
            Some((config, policy)) => Self {
                families: policy.confirmation_families().map(str::to_owned).collect(),
                config: Some(config),
            },
            None => Self {
                families: DEFAULT_LAUNCH_CONFIRMATION_FAMILIES
                    .map(str::to_owned)
                    .into(),
                config: None,
            },
        }
    }

    fn model_family(&self, provider: &str, model: &str) -> Option<&str> {
        let config = self.config.as_ref()?;
        find_model(config, provider, model).ok()?.family.as_str()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LaunchGate<'a> {
    pub policy: &'a Policy,
    pub installed: Option<&'a InstalledFamilies>,
}

pub enum GateDecision<'a> {
    Free,
    Confirm { family: &'a str },
}

impl GateDecision<'_> {
    pub fn reason(&self) -> Option<String> {
        match self {
            Self::Free => None,
            Self::Confirm { family } => Some(format!(
                "la familia {family} requiere confirmación del usuario en cada lanzamiento"
            )),
        }
    }
}

impl<'a> LaunchGate<'a> {
    pub fn decide<'c>(
        &'c self,
        provider: &str,
        model: &str,
        family: &'c Value,
    ) -> GateDecision<'c> {
        match self.gated_families(provider, model, family).first() {
            Some(family) => GateDecision::Confirm { family },
            None => GateDecision::Free,
        }
    }

    pub fn requires_confirmation(&self, provider: &str, model: &str, family: &Value) -> bool {
        !self.gated_families(provider, model, family).is_empty()
    }

    fn gated_families<'c>(
        &'c self,
        provider: &str,
        model: &str,
        family: &'c Value,
    ) -> Vec<&'c str> {
        let installed = self
            .installed
            .and_then(|installed| installed.model_family(provider, model));
        let mut families: Vec<&str> = [family.as_str(), installed]
            .into_iter()
            .flatten()
            .filter(|family| self.requires(family))
            .collect();
        families.dedup();
        families
    }

    fn requires(&self, family: &str) -> bool {
        self.policy
            .confirmation_families()
            .any(|item| item == family)
            || self
                .installed
                .is_some_and(|installed| installed.families.contains(family))
    }
}

pub fn night_mode_reason(
    gate: &LaunchGate<'_>,
    state: &ModelState,
    candidate: &NightCandidate<'_>,
) -> Option<String> {
    gate.decide(candidate.provider, candidate.model, candidate.family)
        .reason()
        .or_else(|| {
            (!state.is_authorized(candidate.provider, candidate.model, candidate.version)).then(
                || {
                    format!(
                        "{}/{} no está autorizado ni probado",
                        candidate.provider, candidate.model
                    )
                },
            )
        })
}

pub fn night_mode_rejection(execution: &str, reason: &str) -> String {
    format!("la ejecución {execution} está en modo noche: {reason}")
}
