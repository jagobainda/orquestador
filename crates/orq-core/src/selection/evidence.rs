use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

use crate::config::{Object, Policy, SelectionPolicy};
use crate::progress::is_pause_cut;
use crate::rounding::round_to;

use super::{SelectionError, escalation::penalizes, null_or_default, number, optional_date};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub enum EvaluationSource {
    #[serde(rename = "orquestador")]
    Orchestrator,
    #[serde(rename = "revision")]
    Review,
    #[serde(rename = "objetiva")]
    Objective,
    #[serde(rename = "usuario")]
    User,
    #[serde(other)]
    Unrecognized,
}

impl EvaluationSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unrecognized => "",
            Self::Orchestrator => "orquestador",
            Self::Review => "revision",
            Self::Objective => "objetiva",
            Self::User => "usuario",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum EvaluationOutcome {
    #[serde(rename = "fallo")]
    Failure,
    #[serde(rename = "parcial")]
    Partial,
    #[serde(rename = "exito")]
    Success,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Evaluation {
    pub id: i64,
    #[serde(rename = "fuente")]
    pub source: EvaluationSource,
    #[serde(rename = "fecha")]
    pub date: String,
    #[serde(rename = "resultado")]
    pub outcome: EvaluationOutcome,
    #[serde(rename = "confianza")]
    pub confidence: f64,
    #[serde(rename = "calidad")]
    pub quality: Option<f64>,
    #[serde(rename = "cumplimiento_requisitos")]
    pub requirements: Option<f64>,
    #[serde(rename = "cumplimiento_instrucciones")]
    pub instructions: Option<f64>,
    #[serde(rename = "pruebas_ok")]
    pub passed_tests: Option<u64>,
    #[serde(rename = "pruebas_fallidas")]
    pub failed_tests: Option<u64>,
    #[serde(rename = "correcciones")]
    pub corrections: Option<u64>,
    #[serde(rename = "intervenciones_humanas")]
    pub human_interventions: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Score {
    pub score: f64,
    pub source: EvaluationSource,
    pub confidence: f64,
    pub contradiction: bool,
    pub instructions: Option<f64>,
}

pub fn score(evaluations: &[Evaluation]) -> Option<Score> {
    let recognized = evaluations
        .iter()
        .filter(|evaluation| evaluation.source != EvaluationSource::Unrecognized);
    let top = recognized
        .clone()
        .rev()
        .max_by_key(|evaluation| (evaluation.source, &evaluation.date, evaluation.id))?;
    let contradiction = recognized.clone().any(|evaluation| {
        evaluation.source == EvaluationSource::User && evaluation.outcome != top.outcome
    }) || (recognized
        .clone()
        .any(|evaluation| evaluation.outcome == EvaluationOutcome::Success)
        && recognized
            .clone()
            .any(|evaluation| evaluation.outcome == EvaluationOutcome::Failure));

    let base = match top.outcome {
        EvaluationOutcome::Failure => 0.0,
        EvaluationOutcome::Partial => 0.5,
        EvaluationOutcome::Success => 1.0,
    };
    let passed = top.passed_tests.unwrap_or(0) as f64;
    let total = passed + top.failed_tests.unwrap_or(0) as f64;
    let components = [
        Some(base),
        top.quality,
        top.requirements,
        top.instructions,
        (total != 0.0).then(|| passed / total),
    ];
    let components = components.into_iter().flatten();
    let average = components.clone().sum::<f64>() / components.count() as f64;
    let deductions = (0.1 * top.corrections.unwrap_or(0) as f64).min(0.3)
        + (0.15 * top.human_interventions.unwrap_or(0) as f64).min(0.3);
    let ceiling = if top.outcome == EvaluationOutcome::Failure {
        0.2
    } else {
        1.0
    };
    Some(Score {
        score: (average - deductions).clamp(0.0, ceiling),
        source: top.source,
        confidence: top.confidence,
        contradiction,
        instructions: top.instructions,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoricalAssignment {
    #[serde(rename = "ejecucion_id")]
    pub execution_id: String,
    #[serde(rename = "tarea_id")]
    pub task_id: String,
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    #[serde(rename = "version_modelo")]
    pub version: Option<String>,
    #[serde(rename = "familia")]
    pub family: Option<String>,
    #[serde(rename = "estado")]
    pub state: String,
    #[serde(rename = "causa_fallo")]
    pub failure_cause: Option<String>,
    #[serde(rename = "categorias")]
    pub categories: Vec<String>,
    #[serde(rename = "complejidad")]
    pub complexity: i64,
    #[serde(rename = "inicio", default, deserialize_with = "optional_date")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(rename = "fin", default, deserialize_with = "optional_date")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(rename = "duracion_s")]
    pub duration_seconds: Option<Number>,
    #[serde(rename = "metricas")]
    pub metrics: Option<AssignmentMetrics>,
    #[serde(rename = "evaluaciones", default)]
    pub evaluations: Vec<Evaluation>,
}

impl HistoricalAssignment {
    pub fn is_pause_cut(&self) -> bool {
        is_pause_cut(
            &self.state,
            self.metrics
                .as_ref()
                .and_then(|metrics| metrics.notice.as_str()),
        )
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AssignmentMetrics {
    #[serde(rename = "cuota", default)]
    pub quota: Option<Vec<HistoricalQuota>>,
    #[serde(rename = "aviso", default)]
    pub notice: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistoricalQuota {
    #[serde(rename = "presupuesto", default)]
    pub budget: Option<String>,
    #[serde(rename = "observado", default, deserialize_with = "null_or_default")]
    pub observed: bool,
    #[serde(default)]
    pub delta_pct: Value,
}

#[derive(Debug, Clone)]
pub struct Sample<'a> {
    pub assignment: &'a HistoricalAssignment,
    pub score: Score,
    pub initial_score: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct OperationalFailures<'a> {
    pub count: usize,
    pub categories: BTreeSet<&'a str>,
}

#[derive(Debug, Clone, Default)]
pub struct Evidence<'a> {
    pub samples: Vec<Sample<'a>>,
    pub operational_failures: BTreeMap<(&'a str, &'a str), OperationalFailures<'a>>,
}

pub fn build_evidence<'a>(rows: &'a [HistoricalAssignment], policy: &Policy) -> Evidence<'a> {
    let mut groups = Vec::<Vec<_>>::new();
    let mut group_positions = HashMap::new();
    let mut evidence = Evidence::default();
    for row in rows {
        if row.is_pause_cut() {
            continue;
        }
        let provider = row.provider.as_str();
        let model = row.model.as_str();
        if let Some(cause) = row
            .failure_cause
            .as_deref()
            .filter(|cause| !cause.is_empty())
            && !penalizes(policy, cause).unwrap_or(true)
        {
            let failures = evidence
                .operational_failures
                .entry((provider, model))
                .or_default();
            failures.count += 1;
            failures
                .categories
                .extend(row.categories.iter().map(String::as_str));
            continue;
        }
        let key = (
            &row.execution_id,
            &row.task_id,
            provider,
            model,
            row.version.as_deref(),
            row.family.as_deref(),
        );
        let position = group_positions.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[*position].push(row);
    }
    evidence.samples = groups
        .into_iter()
        .filter_map(|attempts| sample_group(&attempts))
        .collect();
    evidence
}

fn sample_group<'a>(attempts: &[&'a HistoricalAssignment]) -> Option<Sample<'a>> {
    let evaluated = attempts
        .iter()
        .rev()
        .find_map(|&row| score(&row.evaluations).map(|score| (row, score)));
    let (assignment, mut final_score) = evaluated.or_else(|| {
        let &last = attempts.last()?;
        (matches!(last.state.as_str(), "fallido" | "timeout")
            && last
                .failure_cause
                .as_ref()
                .is_some_and(|cause| !cause.is_empty()))
        .then_some((
            last,
            Score {
                score: 0.0,
                source: EvaluationSource::Orchestrator,
                confidence: 0.6,
                contradiction: false,
                instructions: None,
            },
        ))
    })?;
    final_score.score = (final_score.score - 0.1 * (attempts.len() - 1) as f64).max(0.0);
    Some(Sample {
        assignment,
        score: final_score,
        initial_score: score(&attempts[0].evaluations).map(|score| score.score),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EvidenceProfile {
    #[serde(rename = "tareas")]
    pub task_count: usize,
    #[serde(rename = "n_eff")]
    pub effective_samples: f64,
    #[serde(rename = "media")]
    pub mean: f64,
    #[serde(rename = "lcb")]
    pub lower_bound: f64,
    #[serde(rename = "fiabilidad")]
    pub reliability: Option<f64>,
    #[serde(rename = "duracion_mediana_s")]
    pub median_duration_seconds: Option<Number>,
    #[serde(rename = "cuota_mediana")]
    pub median_quota: Object,
}

#[derive(Default)]
struct ProfileTotals<'a> {
    successes: f64,
    failures: f64,
    effective_samples: f64,
    tasks: usize,
    instruction_sum: f64,
    instruction_weight: f64,
    durations: Vec<NumericSample<'a, Number>>,
    quotas: Vec<(&'a str, Vec<NumericSample<'a, Value>>)>,
}

type NumericSample<'a, T> = (&'a T, f64);

pub fn profile<'a, 'b: 'a>(
    samples: impl IntoIterator<Item = &'a Sample<'b>>,
    categories: &[String],
    complexity: Option<f64>,
    policy: &SelectionPolicy,
    now: DateTime<Utc>,
) -> Result<EvidenceProfile, SelectionError> {
    let mut totals = ProfileTotals {
        successes: 1.0,
        failures: 1.0,
        ..ProfileTotals::default()
    };
    let category_set = if categories.len() > 1 {
        categories.iter().collect::<HashSet<_>>()
    } else {
        HashSet::new()
    };
    for sample in samples {
        let row = sample.assignment;
        let overlap = match categories {
            [] => 1.0,
            [category] => f64::from(u8::from(row.categories.contains(category))),
            _ => {
                category_set
                    .iter()
                    .filter(|category| row.categories.contains(category))
                    .count() as f64
                    / categories.len() as f64
            }
        };
        if overlap == 0.0 {
            continue;
        }
        let age = row
            .finished_at
            .or(row.started_at)
            .map_or(0, |date| (now - date).num_days().max(0));
        let half_life = number(policy.half_life_days.as_ref(), "semivida_dias")?;
        if half_life == 0.0 {
            return Err(SelectionError::InvalidValue("semivida_dias"));
        }
        let source = sample.score.source.as_str();
        let weight = overlap
            * number(
                policy.source_weights.get(source),
                sample.score.source.as_str(),
            )?
            * sample.score.confidence
            * 0.5_f64.powf(age as f64 / half_life);
        let weight = if sample.score.contradiction {
            weight * number(policy.contradiction_factor.as_ref(), "factor_contradiccion")?
        } else {
            weight
        };
        if weight <= 0.0 {
            continue;
        }
        let (success_weight, failure_weight) = if let Some(complexity) = complexity {
            let discount = number(policy.complexity_discount.as_ref(), "descuento_complejidad")?;
            let difference = complexity - row.complexity as f64;
            (
                weight * discount.powf(difference.max(0.0)),
                weight * discount.powf((-difference).max(0.0)),
            )
        } else {
            (weight, weight)
        };
        let success = success_weight * sample.score.score;
        let failure = failure_weight * (1.0 - sample.score.score);
        totals.successes += success;
        totals.failures += failure;
        totals.effective_samples += success + failure;
        totals.tasks += 1;
        if let Some(instructions) = sample.score.instructions {
            totals.instruction_sum += weight * instructions;
            totals.instruction_weight += weight;
        }
        if let Some(duration) = row
            .duration_seconds
            .as_ref()
            .map(|duration| (duration, numeric(duration)))
            .filter(|&(_, value)| value != 0.0)
        {
            totals.durations.push(duration);
        }
        for quota in row
            .metrics
            .iter()
            .filter_map(|metrics| metrics.quota.as_ref())
            .flatten()
        {
            if quota.observed
                && let Some(value) = quota.delta_pct.as_f64()
            {
                let budget = quota
                    .budget
                    .as_deref()
                    .ok_or_else(|| SelectionError::MissingKey("presupuesto".into()))?;
                let sample = (&quota.delta_pct, value);
                if let Some((_, values)) = totals.quotas.iter_mut().find(|(key, _)| *key == budget)
                {
                    values.push(sample);
                } else {
                    totals.quotas.push((budget, vec![sample]));
                }
            }
        }
    }
    Ok(totals.finish())
}

impl ProfileTotals<'_> {
    fn finish(self) -> EvidenceProfile {
        let sum = self.successes + self.failures;
        let mean = self.successes / sum;
        let deviation = (self.successes * self.failures / (sum.powi(2) * (sum + 1.0))).sqrt();
        EvidenceProfile {
            task_count: self.tasks,
            effective_samples: round_to(self.effective_samples, 2),
            mean: round_to(mean, 3),
            lower_bound: round_to((mean - 1.645 * deviation).max(0.0), 3),
            reliability: (self.instruction_weight != 0.0)
                .then(|| round_to(self.instruction_sum / self.instruction_weight, 3)),
            median_duration_seconds: median(self.durations, Number::from_f64),
            median_quota: self
                .quotas
                .into_iter()
                .filter_map(|(budget, values)| {
                    Some((
                        budget.to_owned(),
                        median(values, |value| Number::from_f64(value).map(Value::Number))?,
                    ))
                })
                .collect(),
        }
    }
}

pub(super) fn numeric(number: &Number) -> f64 {
    number.as_f64().expect("JSON number fits in f64")
}

fn median<T: Clone>(
    mut values: Vec<NumericSample<'_, T>>,
    from_float: impl Fn(f64) -> Option<T>,
) -> Option<T> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|&(_, left), &(_, right)| {
        left.partial_cmp(&right)
            .unwrap_or_else(|| left.total_cmp(&right))
    });
    let middle = values.len() / 2;
    if values.len().is_multiple_of(2) {
        from_float((values[middle - 1].1 + values[middle].1) / 2.0)
    } else {
        Some(values[middle].0.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatisticsRow {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    pub version: Option<String>,
    #[serde(rename = "categoria")]
    pub category: String,
    #[serde(flatten)]
    pub profile: EvidenceProfile,
    #[serde(rename = "complejidad_media")]
    pub mean_complexity: Option<f64>,
    #[serde(rename = "contradicciones")]
    pub contradictions: usize,
    #[serde(rename = "fuentes")]
    pub sources: Vec<EvaluationSource>,
    #[serde(rename = "fallos_operativos")]
    pub operational_failures: usize,
}

pub fn statistics(
    rows: &[HistoricalAssignment],
    policy: &Policy,
    category: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Vec<StatisticsRow>, SelectionError> {
    let evidence = build_evidence(rows, policy);
    let mut groups = BTreeMap::<_, BTreeMap<_, Vec<_>>>::new();
    let category = category.filter(|value| !value.is_empty());
    for sample in &evidence.samples {
        let row = sample.assignment;
        let categories = groups
            .entry((
                row.provider.as_str(),
                row.model.as_str(),
                row.version.as_deref(),
            ))
            .or_default();
        for name in row
            .categories
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
        {
            if category.is_none_or(|filter| filter == name) {
                categories.entry(name).or_default().push(sample);
            }
        }
    }
    let scored: HashSet<_> = groups
        .keys()
        .map(|&(provider, model, _)| (provider, model))
        .collect();
    for (&(provider, model), failures) in &evidence.operational_failures {
        if !scored.contains(&(provider, model)) {
            groups.insert(
                (provider, model, None),
                failures
                    .categories
                    .iter()
                    .copied()
                    .filter(|name| category.is_none_or(|filter| filter == *name))
                    .map(|name| (name, Vec::new()))
                    .collect(),
            );
        }
    }
    let mut result = Vec::new();
    for ((provider, model, version), categories) in groups {
        for (category, samples) in categories {
            let sources: BTreeMap<_, _> = samples
                .iter()
                .map(|sample| {
                    let source = sample.score.source;
                    (source.as_str(), source)
                })
                .collect();
            let mean_complexity = (!samples.is_empty()).then(|| {
                let total: i64 = samples
                    .iter()
                    .map(|sample| sample.assignment.complexity)
                    .sum();
                round_to(total as f64 / samples.len() as f64, 1)
            });
            result.push(StatisticsRow {
                provider: provider.into(),
                model: model.into(),
                version: version.map(str::to_owned),
                category: category.into(),
                profile: profile(
                    samples.iter().copied(),
                    &[category.into()],
                    None,
                    &policy.selection,
                    now,
                )?,
                mean_complexity,
                contradictions: samples
                    .iter()
                    .filter(|sample| sample.score.contradiction)
                    .count(),
                sources: sources.into_values().collect(),
                operational_failures: evidence
                    .operational_failures
                    .get(&(provider, model))
                    .map_or(0, |failures| failures.count),
            });
        }
    }
    Ok(result)
}
