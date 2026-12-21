mod authorization;
mod candidates;
mod escalation;
mod evidence;
mod night;
mod quota;
mod result;
mod types;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::config::{Config, Policy, ProhibitionMatcher};
use crate::provider::ProviderDescriptor;

use candidates::{Candidate, Eligibility, EvidenceClass, rank_equivalents, tier_rank};
use escalation::{FailureDecision, decide_after_failure, penalizes};
use result::{PolicyNumber, build_result, float_text, selection_reason};

pub use authorization::{Authorization, RegisteredAuthorization, parse_authorizations};
pub use candidates::{PendingModelsInput, pending_models, resolve_integration};
pub use evidence::{
    AssignmentMetrics, Evaluation, EvaluationOutcome, EvaluationSource, Evidence, EvidenceProfile,
    HistoricalAssignment, HistoricalQuota, OperationalFailures, Sample, Score, StatisticsRow,
    build_evidence, profile, score, statistics,
};
pub use night::{
    ExecutionMode, GateDecision, InstalledFamilies, LaunchGate, NightCandidate, night_mode_reason,
    night_mode_rejection,
};
pub use quota::{assess_quota, orchestrator_budgets};
pub use types::*;

pub(crate) use types::null_or_default;
use types::optional_date;

pub struct SelectionInput<'a> {
    pub config: &'a Config,
    pub policy: &'a Policy,
    pub task: &'a Task,
    pub capacity: &'a Capacity,
    pub descriptors: &'a [ProviderDescriptor],
    pub history: &'a [HistoricalAssignment],
    pub options: SelectionOptions<'a>,
    pub now: DateTime<Utc>,
}

struct Thresholds<'a> {
    minimum: PolicyNumber<'a>,
    quality_floor: PolicyNumber<'a>,
    margin: f64,
    tier: Option<usize>,
}

impl<'a> Thresholds<'a> {
    fn new(policy: &'a Policy, criticality: &str) -> Result<Self, SelectionError> {
        let selection = &policy.selection;
        let missing = || SelectionError::UnknownCriticality(criticality.into());
        let minimum = selection.min_samples.get(criticality).ok_or_else(missing)?;
        let floor = selection.min_quality.get(criticality).ok_or_else(missing)?;
        let margin = selection
            .equivalence_margin
            .get(criticality)
            .ok_or_else(missing)?;
        let tier = selection
            .min_tier_without_evidence
            .get(criticality)
            .ok_or_else(missing)?;
        Ok(Self {
            minimum: PolicyNumber::new(minimum, "min_muestras")?,
            quality_floor: PolicyNumber::new(floor, "calidad_minima")?,
            margin: margin
                .as_f64()
                .filter(|margin| margin.is_finite())
                .ok_or(SelectionError::InvalidValue("margen_equivalencia"))?,
            tier: tier_rank(Some(tier)),
        })
    }

    fn classify(
        &self,
        candidate: &mut Candidate<'_>,
        criticality: &str,
        failure: Option<&FailedModel>,
        escalated_from: Option<(Option<usize>, f64)>,
    ) {
        if let Some(failure) = failure.filter(|failure| failure.reference == candidate.reference) {
            candidate.excluded = Some(format!("fallo previo ({})", failure.cause));
            return;
        }
        let profile = &candidate.profile;
        let sufficient = profile.effective_samples >= self.minimum.value();
        if sufficient && profile.mean < self.quality_floor.value() {
            candidate.class = Some(EvidenceClass::BelowMinimum);
            candidate.excluded = Some(format!(
                "calidad demostrada insuficiente (media {} < {})",
                float_text(profile.mean),
                self.quality_floor,
            ));
            return;
        }
        if sufficient && profile.lower_bound >= self.quality_floor.value() {
            candidate.class = Some(EvidenceClass::Demonstrated);
        } else if candidate.tier() < self.tier {
            candidate.excluded = Some(format!(
                "sin evidencia suficiente y gama inferior a la mínima para criticidad {criticality}"
            ));
            return;
        } else {
            candidate.class = Some(EvidenceClass::Insufficient);
        }
        if let Some((tier, mean)) = escalated_from
            && candidate.tier() < tier
            && !(candidate.class == Some(EvidenceClass::Demonstrated) && profile.mean > mean)
        {
            candidate.excluded = Some("escalado: no mejora al modelo que falló".into());
        }
    }
}

pub fn select(input: SelectionInput<'_>) -> Result<SelectionResult, SelectionError> {
    select_with_override(input, None)
}

pub fn select_with_override(
    input: SelectionInput<'_>,
    forced: Option<ForcedChoice<'_>>,
) -> Result<SelectionResult, SelectionError> {
    let SelectionInput {
        config,
        policy,
        task,
        capacity,
        descriptors,
        history,
        options,
        now,
    } = input;
    let thresholds = Thresholds::new(policy, &task.criticality)?;
    let inferred_state;
    let state = match options.model_state {
        Some(state) => state,
        None => {
            inferred_state = ModelState {
                authorized: history
                    .iter()
                    .map(|row| {
                        (
                            row.provider.clone(),
                            row.model.clone(),
                            row.version.clone().unwrap_or_default(),
                        )
                    })
                    .collect(),
                ..ModelState::default()
            };
            &inferred_state
        }
    };
    let decision = match options.failure {
        Some(failure) => decide_after_failure(policy, failure, options.attempts)?,
        None => FailureDecision::Continue("delegar"),
    };
    let evidence = build_evidence(history, policy);
    let gate = launch_gate(&input);
    let eligibility = Eligibility {
        config,
        policy,
        gate,
        prohibitions: ProhibitionMatcher::new(policy),
        task,
        capacity,
        descriptors,
        state,
        authors: options.authors,
        exclusions: options.excluded,
        night_execution: options.night_execution,
        now,
    };
    let mut candidates = Vec::new();
    let mut forced_candidate = None;
    for provider in config
        .providers
        .iter()
        .filter(|_| !matches!(decision, FailureDecision::Stop) || forced.is_some())
    {
        for model in &provider.models {
            let samples = evidence.samples.iter().filter(|sample| {
                let row = sample.assignment;
                row.provider == provider.id
                    && row.model == model.id
                    && same_optional_text(row.version.as_deref(), &model.version)
            });
            let profile = profile(
                samples,
                &task.categories,
                task.complexity.as_f64(),
                &policy.selection,
                now,
            )?;
            let failures = evidence
                .operational_failures
                .get(&(provider.id.as_str(), model.id.as_str()))
                .map_or(0, |failures| failures.count);
            let mut candidate =
                Candidate::new(provider, model, candidates.len(), profile, failures);
            if forced.is_some_and(|forced| forced.reference == candidate.reference) {
                let mut candidate = candidate.clone();
                eligibility.evaluate(&mut candidate, true)?;
                if let Some(reason) = candidate.excluded {
                    return Err(SelectionError::Rejected(format!(
                        "{}: {reason}",
                        candidate.reference
                    )));
                }
                if let Some((execution, reason)) = eligibility.night_exclusion(&candidate) {
                    return Err(SelectionError::Rejected(night_mode_rejection(
                        execution, &reason,
                    )));
                }
                thresholds.classify(&mut candidate, &task.criticality, None, None);
                if let Some(reason) = candidate.excluded.take() {
                    candidate
                        .limitations
                        .push(format!("evidencia ignorada: {reason}"));
                }
                forced_candidate = Some(candidate);
            }
            eligibility.evaluate(&mut candidate, false)?;
            candidates.push(candidate);
        }
    }

    let normal = rank_candidates(
        &input,
        &thresholds,
        state,
        &evidence,
        &mut candidates,
        decision,
    )?;
    let Some(forced) = forced else {
        return Ok(normal);
    };
    let Some(candidate) = forced_candidate else {
        return Err(SelectionError::Rejected(format!(
            "modelo desconocido: {}",
            forced.reference
        )));
    };
    let alternative = normal.chosen.as_ref().map_or_else(
        || "orq no habría elegido ningún modelo".into(),
        |chosen| {
            format!(
                "orq habría elegido {}/{} ({})",
                chosen.provider, chosen.model, normal.reason
            )
        },
    );
    let index = candidate.order;
    candidates[index] = candidate;
    Ok(build_result(
        &input,
        "delegar",
        Some((&candidates[index], false)),
        &candidates,
        thresholds.minimum.value(),
        format!(
            "forzado por el orquestador: {}; {alternative}",
            forced.reason
        ),
        state,
    ))
}

fn rank_candidates(
    input: &SelectionInput<'_>,
    thresholds: &Thresholds<'_>,
    state: &ModelState,
    evidence: &Evidence<'_>,
    candidates: &mut [Candidate<'_>],
    decision: FailureDecision<'_>,
) -> Result<SelectionResult, SelectionError> {
    let SelectionInput {
        task,
        policy,
        options,
        ..
    } = *input;
    let mut action = decision.action();
    let minimum = thresholds.minimum.value();
    if matches!(decision, FailureDecision::Stop) {
        return Ok(build_result(
            input,
            action,
            None,
            &[],
            minimum,
            format!(
                "{} intentos: límite alcanzado; comunicar el bloqueo",
                options.attempts.len()
            ),
            state,
        ));
    }
    if let FailureDecision::RetrySame { failure, .. } = decision {
        if let Some(index) = candidates.iter().position(|candidate| {
            candidate.reference == failure.reference && candidate.excluded.is_none()
        }) {
            let candidate = &mut candidates[index];
            candidate.class = Some(if candidate.profile.effective_samples >= minimum {
                EvidenceClass::Demonstrated
            } else {
                EvidenceClass::Insufficient
            });
            let note = if penalizes(policy, &failure.cause).unwrap_or_default() {
                "una corrección acotada al mismo trabajador antes de escalar"
            } else {
                "no penaliza la capacidad del modelo"
            };
            return Ok(build_result(
                input,
                action,
                Some((&candidates[index], false)),
                candidates,
                minimum,
                format!("{}: {note}", failure.cause),
                state,
            ));
        }
        action = "reasignar";
    }

    let escalated_from = options
        .failure
        .filter(|_| action == "escalar")
        .and_then(|failure| {
            candidates
                .iter()
                .find(|candidate| candidate.reference == failure.reference)
        })
        .map(|candidate| (candidate.tier(), candidate.profile.mean));
    for candidate in candidates
        .iter_mut()
        .filter(|candidate| candidate.excluded.is_none())
    {
        thresholds.classify(
            candidate,
            &task.criticality,
            options.failure,
            escalated_from,
        );
    }
    let eligible: Vec<_> = candidates
        .iter()
        .filter(|candidate| candidate.excluded.is_none())
        .collect();
    if eligible.is_empty() {
        return Ok(build_result(
            input, "esperar_o_resolver_directamente", None, candidates, minimum,
            "ningún candidato cumple capacidades, calidad mínima y cuota; secuenciar, esperar reset o resolver directamente".into(),
            state,
        ));
    }

    let mut equivalents = equivalent_candidates(&eligible, task, thresholds.margin);
    rank_equivalents(&mut equivalents, &task.role, thresholds.margin, minimum);
    let exploration = exploration_candidate(
        &eligible,
        &equivalents,
        task,
        policy,
        &launch_gate(input),
        options,
    )?;
    let preferred = equivalents
        .first()
        .copied()
        .ok_or(SelectionError::InvalidValue("margen_equivalencia"))?;
    let chosen = exploration.unwrap_or(preferred);
    let reason = selection_reason(
        chosen,
        &equivalents,
        exploration.is_some(),
        thresholds,
        input,
        evidence,
        action,
    )?;
    Ok(build_result(
        input,
        action,
        Some((chosen, exploration.is_some())),
        candidates,
        minimum,
        reason,
        state,
    ))
}

fn equivalent_candidates<'a>(
    eligible: &[&'a Candidate<'a>],
    task: &Task,
    margin: f64,
) -> Vec<&'a Candidate<'a>> {
    let demonstrated = eligible
        .iter()
        .copied()
        .filter(|candidate| candidate.class == Some(EvidenceClass::Demonstrated));
    if let Some(best) = demonstrated.clone().max_by(|left, right| {
        left.profile
            .lower_bound
            .total_cmp(&right.profile.lower_bound)
            .then_with(|| left.profile.mean.total_cmp(&right.profile.mean))
    }) {
        return demonstrated
            .filter(|candidate| {
                candidate.profile.lower_bound >= best.profile.lower_bound - margin
                    && candidate.profile.mean >= best.profile.mean - margin
            })
            .collect();
    }
    let key = |candidate: &&Candidate<'_>| {
        let hypothesis = candidate.model.hypotheses.as_ref().map_or(0, |hypotheses| {
            task.categories
                .iter()
                .map(
                    |category| match hypotheses.get(category).map(String::as_str) {
                        Some("favorable") => 1,
                        Some("desfavorable") => -1,
                        _ => 0,
                    },
                )
                .sum::<i64>()
        });
        (candidate.tier(), hypothesis)
    };
    let best = eligible
        .iter()
        .max_by_key(|candidate| key(candidate))
        .map(key);
    eligible
        .iter()
        .copied()
        .filter(|candidate| Some(key(candidate)) == best)
        .collect()
}

fn exploration_candidate<'a>(
    eligible: &[&'a Candidate<'a>],
    equivalents: &[&Candidate<'_>],
    task: &Task,
    policy: &Policy,
    gate: &LaunchGate<'_>,
    options: SelectionOptions<'_>,
) -> Result<Option<&'a Candidate<'a>>, SelectionError> {
    let Some(prior) = options
        .prior_explorations
        .filter(|_| options.failure.is_none())
    else {
        return Ok(None);
    };
    let exploration = &policy.exploration;
    if !matches!(task.criticality.as_str(), "baja" | "media")
        || !required_flag(exploration.enabled.as_ref(), "habilitada")?
    {
        return Ok(None);
    }
    let criticalities = exploration
        .criticalities
        .as_ref()
        .ok_or_else(|| SelectionError::MissingKey("criticidades".into()))?;
    let allowed = criticalities
        .as_array()
        .is_some_and(|values| values.iter().any(|value| *value == task.criticality));
    if !allowed
        || (!task.verifiable
            && required_flag(
                exploration.require_verifiable.as_ref(),
                "requiere_verificable",
            )?)
        || (!task.reversible
            && required_flag(
                exploration.require_reversible.as_ref(),
                "requiere_reversible",
            )?)
    {
        return Ok(None);
    }
    let fraction = (prior.iter().filter(|&&exploration| exploration).count() + 1) as f64
        / (prior.len() + 1) as f64;
    if fraction > number(exploration.max_fraction.as_ref(), "fraccion_max")? {
        return Ok(None);
    }
    Ok(eligible
        .iter()
        .copied()
        .filter(|candidate| {
            candidate.class == Some(EvidenceClass::Insufficient)
                && candidate
                    .quota
                    .as_ref()
                    .is_some_and(|quota| quota.state == QuotaState::Normal)
                && !gate.requires_confirmation(
                    &candidate.provider.id,
                    &candidate.model.id,
                    &candidate.model.family,
                )
                && !equivalents
                    .iter()
                    .any(|equivalent| candidate.order == equivalent.order)
        })
        .min_by(|left, right| {
            left.profile
                .effective_samples
                .total_cmp(&right.profile.effective_samples)
                .then_with(|| left.tier().cmp(&right.tier()))
                .then_with(|| left.order.cmp(&right.order))
        }))
}

fn launch_gate<'a>(input: &SelectionInput<'a>) -> LaunchGate<'a> {
    LaunchGate {
        policy: input.policy,
        installed: input.options.installed_families,
        authorizations: input.options.authorizations,
        task: input.task.id.as_ref().and_then(Value::as_str),
    }
}

fn same_optional_text(left: Option<&str>, right: &Value) -> bool {
    match left {
        Some(text) => right.as_str() == Some(text),
        None => right.is_null(),
    }
}

fn required_flag(value: Option<&Value>, key: &'static str) -> Result<bool, SelectionError> {
    let value = value.ok_or_else(|| SelectionError::MissingKey(key.into()))?;
    value.as_bool().ok_or(SelectionError::InvalidValue(key))
}

fn number(value: Option<&Value>, key: &'static str) -> Result<f64, SelectionError> {
    let value = value.ok_or_else(|| SelectionError::MissingKey(key.into()))?;
    value.as_f64().ok_or(SelectionError::InvalidValue(key))
}
