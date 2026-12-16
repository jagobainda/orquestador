mod candidates;
mod evidence;
mod quota;
mod result;
pub mod short_sort;
mod types;

use chrono::{DateTime, Utc};
use serde_json::{Number, Value};

use crate::config::{Config, Model, Policy, Provider, prohibition};
use crate::provider::ProviderDescriptor;
use crate::python::{python_number, python_string_repr, python_truth};

use candidates::{Candidate, Eligibility, EvidenceClass, compare, tier_rank};
use result::build_result;

pub use candidates::{PendingModelsInput, pending_models, resolve_integration};
pub use evidence::{
    AssignmentMetrics, Evaluation, EvaluationOutcome, EvaluationSource, Evidence, EvidenceProfile,
    HistoricalAssignment, HistoricalQuota, OperationalFailures, Sample, Score, StatisticsRow,
    build_evidence, profile, score, statistics,
};
pub use quota::{assess_quota, orchestrator_budgets};
pub use types::*;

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
    minimum: f64,
    minimum_text: &'a Value,
    quality_floor: f64,
    quality_floor_text: &'a Value,
    margin: f64,
    tier: Option<usize>,
}

impl<'a> Thresholds<'a> {
    fn new(policy: &'a Policy, criticality: &str) -> Result<Self, SelectionError> {
        let selection = &policy.selection;
        let missing = || SelectionError::MissingKey(criticality.into());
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
            minimum: number(Some(minimum), "min_muestras")?,
            minimum_text: minimum,
            quality_floor: number(Some(floor), "calidad_minima")?,
            quality_floor_text: floor,
            margin: python_number(margin)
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
        let sufficient = profile.effective_samples >= self.minimum;
        if sufficient && profile.mean < self.quality_floor {
            candidate.class = Some(EvidenceClass::BelowMinimum);
            candidate.excluded = Some(format!(
                "calidad demostrada insuficiente (media {} < {})",
                float_text(profile.mean),
                policy_number_text(self.quality_floor_text),
            ));
            return;
        }
        if sufficient && profile.lower_bound >= self.quality_floor {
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
    let (action, retry_same) = match options.failure {
        Some(failure) => decide_after_failure(policy, failure, options.attempts)?,
        None => ("delegar", false),
    };
    let evidence = build_evidence(history, policy);
    let eligibility = Eligibility {
        config,
        policy,
        task,
        capacity,
        descriptors,
        state,
        authors: options.authors,
        exclusions: options.excluded,
        now,
    };
    let mut candidates = Vec::new();
    let mut forced_candidate = None;
    for provider in config
        .providers
        .iter()
        .filter(|_| action != "detener" || forced.is_some())
    {
        for model in &provider.models {
            let samples = evidence.samples.iter().filter(|sample| {
                let row = sample.assignment;
                row.provider == provider.id
                    && row.model == model.id
                    && same_legacy_text(row.version.as_deref(), &model.version)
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
        action,
        retry_same,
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
        thresholds.minimum,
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
    mut action: &str,
    retry_same: bool,
) -> Result<SelectionResult, SelectionError> {
    let SelectionInput {
        task,
        policy,
        options,
        ..
    } = *input;
    if action == "detener" {
        return Ok(build_result(
            input,
            action,
            None,
            &[],
            thresholds.minimum,
            format!(
                "{} intentos: límite alcanzado; comunicar el bloqueo",
                options.attempts.len()
            ),
            state,
        ));
    }
    if retry_same {
        let failure = options.failure.expect("a retry requires a failure");
        if let Some(index) = candidates.iter().position(|candidate| {
            candidate.reference == failure.reference && candidate.excluded.is_none()
        }) {
            let candidate = &mut candidates[index];
            candidate.class = Some(
                if candidate.profile.effective_samples >= thresholds.minimum {
                    EvidenceClass::Demonstrated
                } else {
                    EvidenceClass::Insufficient
                },
            );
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
                thresholds.minimum,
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
            input, "esperar_o_resolver_directamente", None, candidates, thresholds.minimum,
            "ningún candidato cumple capacidades, calidad mínima y cuota; secuenciar, esperar reset o resolver directamente".into(),
            state,
        ));
    }

    let mut equivalents = equivalent_candidates(&eligible, task, thresholds.margin);
    short_sort::sort_by_less(&mut equivalents, |left, right| {
        compare(
            left,
            right,
            &task.role,
            thresholds.margin,
            thresholds.minimum,
        )
        .is_lt()
    })?;
    let exploration = exploration_candidate(&eligible, &equivalents, task, policy, options)?;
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
        thresholds.minimum,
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
        || !required_truth(exploration.enabled.as_ref(), "habilitada")?
    {
        return Ok(None);
    }
    let criticalities = exploration
        .criticalities
        .as_ref()
        .ok_or_else(|| SelectionError::MissingKey("criticidades".into()))?;
    let allowed = criticalities
        .as_array()
        .is_some_and(|values| values.iter().any(|value| *value == task.criticality))
        || criticalities
            .as_object()
            .is_some_and(|values| values.contains_key(&task.criticality));
    if !allowed
        || (!task.verifiable
            && required_truth(
                exploration.require_verifiable.as_ref(),
                "requiere_verificable",
            )?)
        || (!task.reversible
            && required_truth(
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
                && !policy.requires_launch_confirmation(&candidate.model.family)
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

fn selection_reason(
    chosen: &Candidate<'_>,
    equivalents: &[&Candidate<'_>],
    exploring: bool,
    thresholds: &Thresholds<'_>,
    input: &SelectionInput<'_>,
    evidence: &Evidence<'_>,
    action: &str,
) -> Result<String, SelectionError> {
    let task = input.task;
    let categories = task.categories.join("/");
    let task_count = chosen.profile.task_count;
    let alternatives = equivalents
        .iter()
        .copied()
        .filter(|candidate| candidate.order != chosen.order)
        .map(|candidate| candidate.reference.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut reason = if exploring {
        format!(
            "exploración controlada: tarea de bajo riesgo, verificable y reversible; {} solo tiene {task_count} tareas evaluadas en {categories}",
            chosen.reference
        )
    } else if chosen.class == Some(EvidenceClass::Demonstrated) {
        let mut reason = format!(
            "calidad demostrada en {categories} (media {}, cota inferior {})",
            float_text(chosen.profile.mean),
            float_text(chosen.profile.lower_bound)
        );
        if !alternatives.is_empty() {
            reason.push_str(&format!("; equivalente a {alternatives}: desempate por independencia, fiabilidad, cuota y coste"));
        }
        reason
    } else {
        let weight = float_text(chosen.profile.effective_samples);
        let evidence_reason = if chosen.profile.effective_samples < thresholds.minimum {
            format!(
                "sin evidencia suficiente (peso efectivo {weight} < mínimo {} para criticidad {}; {task_count} tareas)",
                policy_number_text(thresholds.minimum_text),
                task.criticality,
            )
        } else {
            format!(
                "evidencia no concluyente (cota inferior {} < calidad mínima {}; peso efectivo {weight})",
                float_text(chosen.profile.lower_bound),
                policy_number_text(thresholds.quality_floor_text),
            )
        };
        let mut reason = format!(
            "{evidence_reason}: política conservadora por gama configurada ({})",
            chosen.model.tier.as_deref().unwrap_or("None"),
        );
        if !alternatives.is_empty() {
            reason.push_str(&format!(
                "; misma gama que {alternatives}: desempate por independencia, cuota y coste"
            ));
        }
        let other_versions = evidence.samples.iter().filter(|sample| {
            let row = sample.assignment;
            row.provider == chosen.provider.id
                && same_legacy_text(row.family.as_deref(), &chosen.model.family)
                && (row.model != chosen.model.id
                    || !same_legacy_text(row.version.as_deref(), &chosen.model.version))
        });
        let provisional = profile(
            other_versions,
            &task.categories,
            task.complexity.as_f64(),
            &input.policy.selection,
            input.now,
        )?;
        if provisional.task_count != 0 {
            reason.push_str(&format!("; referencia provisional de otras versiones: media {} con {} tareas, no es evidencia de esta",
                float_text(provisional.mean), provisional.task_count));
        }
        reason
    };
    if let Some(failure) = input.options.failure.filter(|_| action == "escalar") {
        reason = format!(
            "escalado tras fallo de {} ({}): {reason}",
            failure.reference, failure.cause
        );
    }
    if let Some((budget, brief_reason)) = &chosen.brief_budget {
        reason.push_str(&format!(
            "; presupuesto {budget} de perfil breve (máx. 1 en vuelo; {brief_reason})"
        ));
    }
    Ok(reason)
}

fn decide_after_failure<'a>(
    policy: &'a Policy,
    failure: &FailedModel,
    attempts: &[Attempt],
) -> Result<(&'a str, bool), SelectionError> {
    let escalation = &policy.escalation;
    let cause = &failure.cause;
    let rule = escalation.causes.get(cause).ok_or_else(|| {
        let mut known: Vec<_> = escalation
            .causes
            .keys()
            .map(|key| python_string_repr(key))
            .collect();
        known.sort();
        SelectionError::UnknownFailureCause {
            cause: cause.clone(),
            known: format!("[{}]", known.join(", ")),
        }
    })?;
    let limit = number(escalation.max_task_attempts.as_ref(), "max_intentos_tarea")?;
    if attempts.len() as f64 >= limit {
        return Ok(("detener", false));
    }
    let action = || {
        rule.get("accion")
            .ok_or_else(|| SelectionError::MissingKey("accion".into()))?
            .as_str()
            .ok_or(SelectionError::InvalidValue("accion"))
    };
    if cause == "cuota" {
        return Ok((action()?, false));
    }
    if !required_truth(rule.get("penaliza"), "penaliza")? {
        return Ok((action()?, true));
    }
    if cause != "capacidad" {
        let previous = attempts
            .iter()
            .filter(|attempt| {
                failure.reference.split_once('/') == Some((&attempt.provider, &attempt.model))
                    && attempt
                        .failure_cause
                        .as_deref()
                        .and_then(|cause| penalizes(policy, cause))
                        .unwrap_or_default()
            })
            .count();
        if previous as f64
            <= number(
                escalation.max_same_model_retries.as_ref(),
                "max_reintentos_mismo_modelo",
            )?
        {
            return Ok((action()?, true));
        }
    }
    Ok(("escalar", false))
}

fn penalizes(policy: &Policy, cause: &str) -> Option<bool> {
    policy
        .escalation
        .causes
        .get(cause)?
        .get("penaliza")
        .map(python_truth)
}

fn same_legacy_text(left: Option<&str>, right: &Value) -> bool {
    match left {
        Some(text) => right.as_str() == Some(text),
        None => right.is_null(),
    }
}

fn nonempty_prohibition<'a>(
    policy: &'a Policy,
    provider: &Provider,
    model: &Model,
) -> Option<&'a str> {
    prohibition(policy, &provider.id, &model.id).filter(|reason| !reason.is_empty())
}

fn required_truth(value: Option<&Value>, key: &'static str) -> Result<bool, SelectionError> {
    value
        .map(python_truth)
        .ok_or_else(|| SelectionError::MissingKey(key.into()))
}

fn number(value: Option<&Value>, key: &'static str) -> Result<f64, SelectionError> {
    let value = value.ok_or_else(|| SelectionError::MissingKey(key.into()))?;
    numeric_value(value).ok_or(SelectionError::InvalidValue(key))
}

fn numeric_value(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_bool().map(|value| u8::from(value).into()))
}

fn policy_number_text(number: &Value) -> String {
    match number {
        Value::Number(number) => number_text(number),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => unreachable!("validated numeric policy setting"),
    }
}

fn number_text(number: &Number) -> String {
    if number.is_f64() {
        float_text(evidence::numeric(number))
    } else {
        number.to_string()
    }
}

fn float_text(value: f64) -> String {
    let text = format!("{value:?}");
    match text.split_once('e') {
        Some((mantissa, exponent)) => {
            let exponent: i32 = exponent.parse().expect("formatted float exponent");
            format!("{mantissa}e{exponent:+03}")
        }
        None => text,
    }
}
