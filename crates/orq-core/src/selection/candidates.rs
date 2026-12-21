use std::cmp::Ordering;
use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::config::{
    Config, Integration, Model, Policy, ProhibitionMatcher, Provider, READ_ONLY_MODES, TIERS,
    resolve_effort, same_model,
};
use crate::provider::ProviderDescriptor;
use crate::rounding::round_to;

use super::evidence::{EvidenceProfile, numeric};
use super::{
    CandidateSummary, Capacity, Confidence, LaunchGate, ModelState, NightCandidate, PendingModel,
    QuotaAssessment, QuotaState, SelectionError, Task, assess_quota, night_mode_reason,
};

pub fn resolve_integration<'a>(
    provider: &'a Provider,
    orchestrator_provider: Option<&str>,
    role: Option<&str>,
) -> Result<&'a Integration, String> {
    let mut usable = provider.integrations.iter().filter(|integration| {
        integration
            .solo_desde
            .as_deref()
            .is_none_or(|source| source.is_empty() || Some(source) == orchestrator_provider)
    });
    let selected = if role == Some("revision") {
        usable.min_by_key(|integration| read_only_rank(&integration.solo_lectura))
    } else {
        usable.next()
    };
    selected.ok_or_else(|| match orchestrator_provider {
        Some(orchestrator) => format!(
            "{}: ninguna integración utilizable desde el orquestador {orchestrator}",
            provider.id
        ),
        None => format!(
            "{}: ninguna integración utilizable sin orquestador indicado",
            provider.id
        ),
    })
}

fn read_only_rank(mode: &str) -> usize {
    READ_ONLY_MODES
        .iter()
        .position(|&value| value == mode)
        .unwrap_or(READ_ONLY_MODES.len())
}

pub(super) fn tier_rank(tier: Option<&str>) -> Option<usize> {
    TIERS.iter().position(|&value| Some(value) == tier)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EvidenceClass {
    Demonstrated = 0,
    Insufficient = 1,
    BelowMinimum = 2,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Independence {
    Independent,
    SameProvider,
    SameModel,
}

#[derive(Clone)]
pub(super) struct Candidate<'a> {
    pub provider: &'a Provider,
    pub model: &'a Model,
    pub reference: String,
    pub order: usize,
    pub profile: EvidenceProfile,
    pub operational_failures: usize,
    pub class: Option<EvidenceClass>,
    pub excluded: Option<String>,
    pub limitations: Vec<String>,
    pub integration: Option<&'a Integration>,
    pub effort: Option<&'a str>,
    pub quota: Option<QuotaAssessment>,
    pub unsandboxed: bool,
    pub brief_budget: Option<(&'a str, String)>,
    independence: Independence,
}

impl<'a> Candidate<'a> {
    pub fn new(
        provider: &'a Provider,
        model: &'a Model,
        order: usize,
        profile: EvidenceProfile,
        operational_failures: usize,
    ) -> Self {
        Self {
            provider,
            model,
            reference: format!("{}/{}", provider.id, model.id),
            order,
            profile,
            operational_failures,
            class: None,
            excluded: None,
            limitations: Vec::new(),
            integration: None,
            effort: None,
            quota: None,
            unsandboxed: false,
            brief_budget: None,
            independence: Independence::Independent,
        }
    }

    pub fn summary(&self) -> CandidateSummary {
        CandidateSummary {
            reference: self.reference.clone(),
            class: self.class.map(|class| class as u8),
            tier: self.model.tier.clone(),
            mean: self.profile.mean,
            lower_bound: self.profile.lower_bound,
            effective_samples: self.profile.effective_samples,
            task_count: self.profile.task_count,
            reliability: self.profile.reliability,
            operational_failures: self.operational_failures,
            excluded: self.excluded.clone(),
            limitations: self.limitations.clone(),
            unsandboxed: self.unsandboxed.then_some(true),
            quota: self.quota.as_ref().map(|quota| quota.state),
        }
    }

    pub fn confidence(&self, minimum: f64) -> Confidence {
        if self.class != Some(EvidenceClass::Demonstrated) {
            Confidence::Low
        } else if self.profile.effective_samples >= 2.0 * minimum {
            Confidence::High
        } else {
            Confidence::Medium
        }
    }

    pub fn tier(&self) -> Option<usize> {
        tier_rank(self.model.tier.as_deref())
    }
}

pub(super) struct Eligibility<'a> {
    pub config: &'a Config,
    pub policy: &'a Policy,
    pub gate: LaunchGate<'a>,
    pub prohibitions: ProhibitionMatcher<'a>,
    pub task: &'a Task,
    pub capacity: &'a Capacity,
    pub descriptors: &'a [ProviderDescriptor],
    pub state: &'a ModelState,
    pub authors: &'a [String],
    pub exclusions: &'a [String],
    pub night_execution: Option<&'a str>,
    pub now: DateTime<Utc>,
}

impl<'a> Eligibility<'a> {
    pub fn evaluate(
        &self,
        candidate: &mut Candidate<'a>,
        forced: bool,
    ) -> Result<(), SelectionError> {
        candidate.excluded = match self.exclusion(candidate, forced)? {
            None if !forced => self
                .night_exclusion(candidate)
                .map(|(_, reason)| format!("modo noche: {reason}")),
            excluded => excluded,
        };
        Ok(())
    }

    pub fn night_exclusion(&self, candidate: &Candidate<'_>) -> Option<(&'a str, String)> {
        let execution = self.night_execution?;
        let model = candidate.model;
        night_mode_reason(
            &self.gate,
            self.state,
            &NightCandidate {
                provider: &candidate.provider.id,
                model: &model.id,
                family: &model.family,
                version: &model.version,
            },
        )
        .map(|reason| (execution, reason))
    }

    fn exclusion(
        &self,
        candidate: &mut Candidate<'a>,
        forced: bool,
    ) -> Result<Option<String>, SelectionError> {
        let provider = candidate.provider;
        let model = candidate.model;
        let role = self.task.role.as_str();
        if let Some(reason) = self
            .state
            .ban_reason(&provider.id, &model.id, &model.version)
        {
            return Ok(Some(format!("baneado por el usuario: {reason}")));
        }
        if self.exclusions.contains(&candidate.reference) {
            return Ok(Some("descartado por el usuario para esta tarea".into()));
        }
        if role == "revision" {
            candidate.independence = self.independence(candidate);
            if candidate.independence == Independence::SameModel {
                return Ok(Some("mismo modelo que un autor de la tarea".into()));
            }
        }
        if let Some(reason) = self.prohibitions.reason(&provider.id, &model.id) {
            return Ok(Some(format!("prohibido: {reason}")));
        }
        if !provider.enabled || provider.verification_state != "verificado" {
            return Ok(Some(format!(
                "proveedor deshabilitado ({})",
                provider.verification_state
            )));
        }
        if !model.enabled {
            return Ok(Some("modelo deshabilitado".into()));
        }
        if model
            .roles
            .as_ref()
            .is_some_and(|roles| !roles.contains(&self.task.role))
        {
            return Ok(Some(format!("rol {role} no admitido")));
        }
        let integration = match resolve_integration(
            provider,
            self.capacity.orchestrator_provider(),
            Some(role),
        ) {
            Ok(integration) => integration,
            Err(reason) => return Ok(Some(reason)),
        };
        candidate.integration = Some(integration);
        if !is_verified(integration, self.descriptors) {
            return Ok(Some(format!(
                "adaptador {} sin verificar",
                integration.adaptador
            )));
        }
        if matches!(role, "revision" | "exploracion")
            && matches!(integration.solo_lectura.as_str(), "no" | "no_verificada")
        {
            return Ok(Some("sin modo de solo lectura verificado".into()));
        }
        if matches!(role, "implementacion" | "integracion") && !integration.escritura {
            return Ok(Some("sin permiso de escritura".into()));
        }
        if let Some(limit) = sandbox_limit(self.task, integration) {
            if !self.task.unsandboxed_authorized {
                return Ok(Some(limit));
            }
            candidate.unsandboxed = true;
            candidate
                .limitations
                .push("lanzar con --sin-sandbox-autorizado (autorizado por el usuario)".into());
        }
        let (effort, limitation) = resolve_effort(provider, model, Some(integration));
        if model.effort.is_some() && effort.is_none() {
            return Ok(limitation);
        }
        candidate.effort = effort;
        candidate.limitations.extend(limitation);
        match availability(self.capacity, &candidate.reference) {
            Some("no_disponible") => return Ok(Some("no disponible en esta sesión".into())),
            None if self
                .capacity
                .models
                .get(&candidate.reference)
                .is_none_or(serde_json::Value::is_null) =>
            {
                candidate
                    .limitations
                    .push("ID no comprobado en esta sesión: verificar antes de lanzar".into());
            }
            _ => {}
        }
        let quota = assess_quota(self.config, self.policy, model, self.capacity, self.now)?;
        let state = quota.state;
        candidate
            .limitations
            .extend(quota.limitations.iter().cloned());
        for (budget, margin) in &quota.headroom_by_budget {
            if let Some(typical) = candidate
                .profile
                .median_quota
                .get(budget)
                .and_then(Value::as_f64)
                && *margin > 0.0
                && typical >= *margin
            {
                candidate.limitations.push(format!(
                    "consumo típico {} % ≥ margen {} % en {budget}",
                    round_to(typical, 3),
                    round_to(*margin, 3)
                ));
            }
        }
        let quota_exclusion = matches!(state, QuotaState::Exhausted | QuotaState::Reserve)
            .then(|| format!("cuota en {}: {}", state.as_str(), quota.details.join("; ")));
        candidate.quota = Some(quota);
        if let Some(reason) = quota_exclusion {
            if !forced || state == QuotaState::Exhausted {
                return Ok(Some(reason));
            }
            candidate
                .limitations
                .push(format!("reserva ignorada: {reason}"));
        }
        self.concurrency_exclusion(candidate, state, forced)
    }

    fn independence(&self, candidate: &Candidate<'_>) -> Independence {
        if self
            .authors
            .iter()
            .any(|author| same_model(self.config, author, &candidate.reference))
        {
            Independence::SameModel
        } else if self
            .authors
            .iter()
            .any(|author| author.split('/').next() == Some(candidate.provider.id.as_str()))
        {
            Independence::SameProvider
        } else {
            Independence::Independent
        }
    }

    fn concurrency_exclusion(
        &self,
        candidate: &mut Candidate<'a>,
        state: QuotaState,
        forced: bool,
    ) -> Result<Option<String>, SelectionError> {
        let provider = candidate.provider;
        let in_flight = self
            .capacity
            .in_flight
            .get(&provider.id)
            .copied()
            .unwrap_or(0);
        for id in &candidate.model.budgets {
            let budget = self
                .config
                .budgets
                .get(id)
                .ok_or_else(|| SelectionError::MissingKey(id.clone()))?;
            let mut limit = budget.max_in_flight;
            if budget.profile.as_deref() == Some("breve") {
                match brief_profile(self.task) {
                    Ok(reason) => candidate.brief_budget = Some((id, reason)),
                    Err(reason) => return Ok(Some(format!("{id}: {reason}"))),
                }
                limit = Some(limit.unwrap_or(1).min(1));
            }
            if let Some(limit) = limit {
                let count = self
                    .capacity
                    .in_flight_by_budget
                    .as_ref()
                    .and_then(|budgets| budgets.get(id).copied())
                    .unwrap_or(in_flight);
                if count >= limit {
                    let reason =
                        format!("concurrencia máxima del presupuesto {id} ({count}/{limit})");
                    if !forced {
                        return Ok(Some(reason));
                    }
                    candidate
                        .limitations
                        .push(format!("concurrencia ignorada: {reason}"));
                }
            }
        }
        if in_flight >= provider.max_concurrency {
            let reason = format!(
                "concurrencia máxima ({in_flight}/{})",
                provider.max_concurrency
            );
            if !forced {
                return Ok(Some(reason));
            }
            candidate
                .limitations
                .push(format!("concurrencia ignorada: {reason}"));
        }
        if matches!(state, QuotaState::Pressure | QuotaState::Unknown) {
            if in_flight >= 1 {
                let reason = format!(
                    "cuota {}: tandas de uno en este presupuesto",
                    state.as_str()
                );
                if !forced {
                    return Ok(Some(reason));
                }
                candidate
                    .limitations
                    .push(format!("concurrencia ignorada: {reason}"));
            }
            candidate.limitations.push(format!(
                "cuota {}: refrescar antes de lanzar y una sola tarea",
                state.as_str()
            ));
        }
        Ok(None)
    }
}

fn availability<'a>(capacity: &'a Capacity, reference: &str) -> Option<&'a str> {
    capacity
        .models
        .get(reference)
        .and_then(serde_json::Value::as_str)
}

fn is_verified(integration: &Integration, descriptors: &[ProviderDescriptor]) -> bool {
    descriptors
        .iter()
        .flat_map(|descriptor| descriptor.integrations)
        .find(|descriptor| descriptor.id == integration.adaptador)
        .is_some_and(|descriptor| descriptor.verified)
}

fn sandbox_limit(task: &Task, integration: &Integration) -> Option<String> {
    if integration.escritura_comandos == Some(false) {
        let requirements: Vec<_> = [
            (task.role == "integracion", "integración"),
            (task.requires_build, "build"),
            (task.requires_command_write, "escritura desde comandos"),
        ]
        .into_iter()
        .filter_map(|(required, label)| required.then_some(label))
        .collect();
        if !requirements.is_empty() {
            return Some(format!(
                "el sandbox de comandos no permite escribir (requerido por {})",
                requirements.join(", ")
            ));
        }
    }
    (task.requires_network && integration.red == Some(false))
        .then(|| "el sandbox no tiene acceso a red (requiere_red)".into())
}

fn brief_profile(task: &Task) -> Result<String, String> {
    let role = task.role.as_str();
    let complexity = &task.complexity;
    match task.duration.as_deref() {
        Some("larga") => {
            Err("presupuesto de perfil breve: no admite tareas de duración larga".into())
        }
        Some("corta") => Ok("tarea de duración corta".into()),
        _ if matches!(role, "revision" | "exploracion") => Ok(format!("tarea breve ({role})")),
        _ if role == "implementacion" && complexity.as_f64().is_some_and(|value| value <= 2.0) => {
            Ok(format!("complejidad baja ({complexity})"))
        }
        _ => Err(format!(
            "presupuesto de perfil breve: solo tareas de complejidad baja (<=2), revisión/exploración o duracion='corta' (no {role} de complejidad {complexity})"
        )),
    }
}

pub(super) fn rank_equivalents(
    equivalents: &mut Vec<&Candidate<'_>>,
    role: &str,
    margin: f64,
    minimum: f64,
) {
    let best_reliability = equivalents
        .iter()
        .filter_map(|candidate| candidate.profile.reliability)
        .max_by(f64::total_cmp);
    let shared_budget = shared_budget(equivalents);
    let mut ranked: Vec<_> = equivalents
        .iter()
        .map(|&candidate| {
            let key = TieBreak {
                independence: candidate.independence,
                quota_state: candidate.quota.as_ref().map(|quota| quota.state),
                read_only: candidate
                    .integration
                    .filter(|_| role == "revision")
                    .map(|integration| read_only_rank(&integration.solo_lectura)),
                reliability_band: reliability_band(
                    candidate.profile.reliability,
                    best_reliability,
                    margin,
                ),
                confidence: candidate.confidence(minimum),
                budget_consumption: shared_budget
                    .and_then(|budget| candidate.profile.median_quota.get(budget))
                    .and_then(Value::as_f64),
                tier: candidate.tier(),
                negative_headroom: candidate
                    .quota
                    .as_ref()
                    .and_then(|quota| quota.headroom)
                    .map(|headroom| -headroom),
                duration: candidate
                    .profile
                    .median_duration_seconds
                    .as_ref()
                    .map(numeric),
                provider: &candidate.provider.id,
                model: &candidate.model.id,
            };
            (key, candidate)
        })
        .collect();
    ranked.sort_by(|(left, _), (right, _)| left.compare(right));
    *equivalents = ranked.into_iter().map(|(_, candidate)| candidate).collect();
}

struct TieBreak<'a> {
    independence: Independence,
    quota_state: Option<QuotaState>,
    read_only: Option<usize>,
    reliability_band: u8,
    confidence: Confidence,
    budget_consumption: Option<f64>,
    tier: Option<usize>,
    negative_headroom: Option<f64>,
    duration: Option<f64>,
    provider: &'a str,
    model: &'a str,
}

impl TieBreak<'_> {
    fn compare(&self, other: &Self) -> Ordering {
        self.independence
            .cmp(&other.independence)
            .then(self.quota_state.cmp(&other.quota_state))
            .then(self.read_only.cmp(&other.read_only))
            .then(self.reliability_band.cmp(&other.reliability_band))
            .then(self.confidence.cmp(&other.confidence))
            .then(unknown_last(
                self.budget_consumption,
                other.budget_consumption,
            ))
            .then(self.tier.cmp(&other.tier))
            .then(unknown_last(
                self.negative_headroom,
                other.negative_headroom,
            ))
            .then(unknown_last(self.duration, other.duration))
            .then(self.provider.cmp(other.provider))
            .then(self.model.cmp(other.model))
    }
}

fn reliability_band(reliability: Option<f64>, best: Option<f64>, margin: f64) -> u8 {
    match (reliability, best) {
        (Some(reliability), Some(best)) if reliability >= best - margin => 0,
        (None, _) => 1,
        _ => 2,
    }
}

fn shared_budget<'a>(equivalents: &[&'a Candidate<'_>]) -> Option<&'a str> {
    let mut counts = BTreeMap::<&str, usize>::new();
    for budget in equivalents
        .iter()
        .flat_map(|candidate| candidate.profile.median_quota.keys())
    {
        *counts.entry(budget).or_default() += 1;
    }
    counts
        .into_iter()
        .find(|&(_, count)| count >= 2)
        .map(|(budget, _)| budget)
}

fn unknown_last(left: Option<f64>, right: Option<f64>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.total_cmp(&right),
        _ => left.is_none().cmp(&right.is_none()),
    }
}

pub struct PendingModelsInput<'a> {
    pub config: &'a Config,
    pub policy: &'a Policy,
    pub state: &'a ModelState,
    pub capacity: &'a Capacity,
    pub descriptors: &'a [ProviderDescriptor],
    pub criticality: &'a str,
    pub provider_filter: Option<&'a str>,
    pub now: DateTime<Utc>,
}

pub fn pending_models(input: PendingModelsInput<'_>) -> Result<Vec<PendingModel>, SelectionError> {
    let PendingModelsInput {
        config,
        policy,
        state,
        capacity,
        descriptors,
        criticality,
        provider_filter,
        now,
    } = input;
    let minimum_tier = tier_rank(Some(
        policy
            .selection
            .min_tier_without_evidence
            .get(criticality)
            .ok_or_else(|| SelectionError::UnknownCriticality(criticality.into()))?,
    ));
    let prohibitions = ProhibitionMatcher::new(policy);
    let mut models = Vec::new();
    for provider in &config.providers {
        if provider_filter.is_some_and(|id| !id.is_empty() && id != provider.id)
            || !provider.enabled
            || provider.verification_state != "verificado"
        {
            continue;
        }
        let Ok(integration) = resolve_integration(provider, capacity.orchestrator_provider(), None)
        else {
            continue;
        };
        if !is_verified(integration, descriptors) {
            continue;
        }
        for model in &provider.models {
            if !model.enabled
                || tier_rank(model.tier.as_deref()) < minimum_tier
                || prohibitions.reason(&provider.id, &model.id).is_some()
                || state
                    .ban_reason(&provider.id, &model.id, &model.version)
                    .is_some()
                || state.is_authorized(&provider.id, &model.id, &model.version)
            {
                continue;
            }
            let (effort, _) = resolve_effort(provider, model, Some(integration));
            let reference = format!("{}/{}", provider.id, model.id);
            if (model.effort.is_some() && effort.is_none())
                || availability(capacity, &reference) == Some("no_disponible")
            {
                continue;
            }
            let quota = assess_quota(config, policy, model, capacity, now)?.state;
            if !capacity.budgets.is_empty()
                && matches!(quota, QuotaState::Exhausted | QuotaState::Reserve)
            {
                continue;
            }
            models.push(PendingModel {
                reference,
                provider: provider.id.clone(),
                model: model.id.clone(),
                version: model.version.clone(),
                tier: model.tier.clone(),
                effort: effort.map(str::to_owned),
                quota,
                budgets: model.budgets.clone(),
            });
        }
    }
    Ok(models)
}
