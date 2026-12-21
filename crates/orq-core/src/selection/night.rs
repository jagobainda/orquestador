use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::config::{Config, DEFAULT_LAUNCH_CONFIRMATION_FAMILIES, Model, Policy, find_model};

use super::{ModelState, RegisteredAuthorization};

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
    pub alias: Option<&'a str>,
    pub family: &'a Value,
    pub version: &'a Value,
}

impl<'a> NightCandidate<'a> {
    pub fn configured(provider: &'a str, model: &'a Model) -> Self {
        Self {
            provider,
            model: &model.id,
            alias: model.alias.as_ref().and_then(Value::as_str),
            family: &model.family,
            version: &model.version,
        }
    }
}

#[derive(Debug, Clone)]
pub struct InstalledFamilies {
    families: BTreeSet<String>,
    config: Option<Config>,
}

impl InstalledFamilies {
    pub fn new(config: Option<Config>, policy: Option<&Policy>) -> Self {
        let families = match policy {
            Some(policy) => policy.confirmation_families().map(str::to_owned).collect(),
            None => DEFAULT_LAUNCH_CONFIRMATION_FAMILIES
                .map(str::to_owned)
                .into(),
        };
        Self { families, config }
    }

    fn models(&self, candidate: &NightCandidate<'_>) -> Vec<&Model> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        let mut models: Vec<&Model> = Vec::new();
        for name in [Some(candidate.model), candidate.alias]
            .into_iter()
            .flatten()
        {
            if let Ok(model) = find_model(config, candidate.provider, name)
                && !models.iter().any(|known| known.id == model.id)
            {
                models.push(model);
            }
        }
        models
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LaunchGate<'a> {
    pub policy: &'a Policy,
    pub installed: Option<&'a InstalledFamilies>,
    pub authorizations: &'a [RegisteredAuthorization],
    pub task: Option<&'a str>,
}

pub enum GateDecision<'a> {
    Free,
    Covered(i64),
    Confirm {
        family: &'a str,
        exhausted: Option<&'a RegisteredAuthorization>,
    },
}

impl GateDecision<'_> {
    pub fn reason(&self) -> Option<String> {
        match self {
            Self::Free | Self::Covered(_) => None,
            Self::Confirm {
                family,
                exhausted: Some(authorization),
            } => Some(format!(
                "la autorización {} de {family} ya agotó sus {} lanzamientos",
                authorization.id,
                authorization
                    .authorization
                    .max_launches
                    .unwrap_or(authorization.launches)
            )),
            Self::Confirm { family, .. } => Some(format!(
                "la familia {family} requiere confirmación del usuario en cada lanzamiento"
            )),
        }
    }

    pub fn authorization_id(&self) -> Option<i64> {
        match self {
            Self::Covered(id) => Some(*id),
            _ => None,
        }
    }
}

impl<'a> LaunchGate<'a> {
    pub fn decide<'c>(&'c self, candidate: &NightCandidate<'c>) -> GateDecision<'c> {
        match self.gated_families(candidate).as_slice() {
            [] => GateDecision::Free,
            [family] => {
                let found = self.authorizations.iter().find(|authorization| {
                    authorization.authorization.family == *family
                        && authorization.covers_task(self.task)
                });
                match found {
                    Some(authorization) if !authorization.is_exhausted() => {
                        GateDecision::Covered(authorization.id)
                    }
                    exhausted => GateDecision::Confirm { family, exhausted },
                }
            }
            [family, ..] => GateDecision::Confirm {
                family,
                exhausted: None,
            },
        }
    }

    pub fn requires_confirmation(&self, candidate: &NightCandidate<'_>) -> bool {
        !self.gated_families(candidate).is_empty()
    }

    pub fn requires_family(&self, family: &str) -> bool {
        self.policy
            .confirmation_families()
            .any(|item| item == family)
            || self
                .installed
                .is_some_and(|installed| installed.families.contains(family))
    }

    fn gated_families<'c>(&'c self, candidate: &NightCandidate<'c>) -> Vec<&'c str> {
        let installed = self.installed_models(candidate);
        let mut families: Vec<&str> = Vec::new();
        for family in std::iter::once(candidate.family)
            .chain(installed.iter().map(|model| &model.family))
            .filter_map(Value::as_str)
        {
            if self.requires_family(family) && !families.contains(&family) {
                families.push(family);
            }
        }
        families
    }

    fn installed_models(&self, candidate: &NightCandidate<'_>) -> Vec<&'a Model> {
        self.installed
            .map(|installed| installed.models(candidate))
            .unwrap_or_default()
    }

    fn untested<'c>(
        &'c self,
        state: &ModelState,
        candidate: &NightCandidate<'c>,
    ) -> Option<&'c str> {
        let installed = self.installed_models(candidate);
        std::iter::once((candidate.model, candidate.version))
            .chain(
                installed
                    .iter()
                    .map(|model| (model.id.as_str(), &model.version)),
            )
            .find(|(model, version)| !state.is_authorized(candidate.provider, model, version))
            .map(|(model, _)| model)
    }

    fn installed_ban(&self, state: &ModelState, candidate: &NightCandidate<'_>) -> Option<String> {
        self.installed_models(candidate)
            .into_iter()
            .find_map(|model| {
                state
                    .ban_reason(candidate.provider, &model.id, &model.version)
                    .map(|reason| {
                        format!(
                            "{}/{} está baneado por el usuario: {reason}",
                            candidate.provider, model.id
                        )
                    })
            })
    }
}

pub fn night_mode_reason(
    gate: &LaunchGate<'_>,
    state: &ModelState,
    candidate: &NightCandidate<'_>,
) -> Option<String> {
    gate.decide(candidate).reason().or_else(|| {
        gate.installed_ban(state, candidate).or_else(|| {
            gate.untested(state, candidate).map(|model| {
                format!(
                    "{}/{model} no está autorizado ni probado",
                    candidate.provider
                )
            })
        })
    })
}

pub fn night_mode_rejection(execution: &str, reason: &str) -> String {
    format!("la ejecución {execution} está en modo noche: {reason}")
}
