use std::collections::BTreeMap;

use chrono::NaiveDate;
use orq_core::progress::canonical_role;
use orq_core::rounding::round_to;
use orq_core::selection::RegisteredAuthorization;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{QueryError, typed};
use crate::commands::context::CommandContext;
use crate::store::history::{ASSIGNMENT_STATES, History};

const DAY_FORMAT: &str = "%Y-%m-%d";
const DAY_SHAPE: &str = "AAAA-MM-DD";
const FLOW_ROLES: [&str; 4] = ["exploracion", "implementacion", "integracion", "revision"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowFilter {
    #[serde(rename = "desde")]
    pub since: Option<NaiveDate>,
    #[serde(rename = "hasta")]
    pub until: Option<NaiveDate>,
    #[serde(rename = "ejecucion")]
    pub execution: Option<String>,
}

impl FlowFilter {
    pub fn parse(
        since: Option<&str>,
        until: Option<&str>,
        execution: Option<&str>,
    ) -> Result<Self, QueryError> {
        let since = since.map(|text| day("--desde", text)).transpose()?;
        let until = until.map(|text| day("--hasta", text)).transpose()?;
        if let (Some(since), Some(until)) = (since, until)
            && since > until
        {
            return Err(QueryError::Rejected(format!(
                "--desde {since} es posterior a --hasta {until}"
            )));
        }
        Ok(Self {
            since,
            until,
            execution: execution.map(str::to_owned),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowReport {
    #[serde(rename = "filtro")]
    pub filter: FlowFilter,
    pub total: FlowTotal,
    #[serde(rename = "ejecuciones")]
    pub executions: Vec<ExecutionMetrics>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowTotal {
    #[serde(rename = "ejecuciones")]
    pub executions: usize,
    #[serde(rename = "ejecuciones_con_asignaciones")]
    pub with_assignments: usize,
    #[serde(rename = "ejecuciones_con_integrador")]
    pub with_integrator: usize,
    #[serde(flatten)]
    pub metrics: FlowMetrics,
    #[serde(rename = "lanzamientos_autorizados", skip_serializing_if = "is_zero")]
    pub authorized_launches: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExecutionMetrics {
    pub id: String,
    #[serde(rename = "fecha")]
    pub date: String,
    #[serde(rename = "estado")]
    pub state: String,
    #[serde(flatten)]
    pub metrics: FlowMetrics,
    #[serde(rename = "autorizaciones", skip_serializing_if = "Vec::is_empty")]
    pub authorizations: Vec<RegisteredAuthorization>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlowMetrics {
    #[serde(rename = "asignaciones")]
    pub assignments: i64,
    #[serde(rename = "por_rol")]
    pub by_role: Map<String, Value>,
    #[serde(rename = "revisiones_por_implementacion")]
    pub reviews_per_implementation: Option<f64>,
    #[serde(rename = "duracion_s")]
    pub duration_s: f64,
    #[serde(rename = "estados")]
    pub states: Map<String, Value>,
    #[serde(rename = "fallos")]
    pub failures: i64,
    #[serde(rename = "fallos_por_causa")]
    pub failures_by_cause: BTreeMap<String, i64>,
    #[serde(rename = "revisiones")]
    pub reviews: ReviewMetrics,
    #[serde(rename = "usuario")]
    pub user: UserMetrics,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReviewMetrics {
    #[serde(rename = "evaluadas")]
    pub evaluated: i64,
    #[serde(rename = "con_problemas")]
    pub with_problems: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UserMetrics {
    #[serde(rename = "evaluaciones")]
    pub evaluations: i64,
    #[serde(rename = "correcciones")]
    pub corrections: i64,
    #[serde(rename = "intervenciones_humanas")]
    pub interventions: i64,
}

#[derive(Deserialize)]
struct ExecutionRow {
    id: String,
    fecha: String,
    estado: String,
}

#[derive(Deserialize)]
struct AssignmentGroup {
    ejecucion_id: String,
    rol: String,
    estado: String,
    causa_fallo: Option<String>,
    asignaciones: i64,
    duracion_s: f64,
}

#[derive(Deserialize)]
struct EvaluationGroup {
    ejecucion_id: String,
    fuente: String,
    resultado: String,
    evaluaciones: i64,
    correcciones: i64,
    intervenciones_humanas: i64,
}

#[derive(Default)]
struct Tally {
    assignments: i64,
    roles: BTreeMap<String, i64>,
    seconds: f64,
    states: BTreeMap<String, i64>,
    failures: BTreeMap<String, i64>,
    reviews: ReviewMetrics,
    user_evaluations: i64,
    corrections: i128,
    interventions: i128,
}

impl Tally {
    fn add_assignments(&mut self, group: &AssignmentGroup) {
        let role = canonical_role(&group.rol);
        self.assignments += group.asignaciones;
        *self.roles.entry(role.to_owned()).or_default() += group.asignaciones;
        self.seconds += group.duracion_s;
        *self.states.entry(group.estado.clone()).or_default() += group.asignaciones;
        if let Some(cause) = &group.causa_fallo {
            *self.failures.entry(cause.clone()).or_default() += group.asignaciones;
        }
    }

    fn add_evaluations(&mut self, group: &EvaluationGroup) {
        match group.fuente.as_str() {
            "revision" => {
                self.reviews.evaluated += group.evaluaciones;
                if group.resultado != "exito" {
                    self.reviews.with_problems += group.evaluaciones;
                }
            }
            "usuario" => self.user_evaluations += group.evaluaciones,
            _ => {}
        }
        self.corrections += i128::from(group.correcciones);
        self.interventions += i128::from(group.intervenciones_humanas);
    }

    fn role(&self, role: &str) -> i64 {
        self.roles.get(role).copied().unwrap_or_default()
    }

    fn metrics(&self) -> Result<FlowMetrics, QueryError> {
        let implementations = self.role("implementacion");
        Ok(FlowMetrics {
            assignments: self.assignments,
            by_role: known_first(&FLOW_ROLES, &self.roles),
            reviews_per_implementation: (implementations > 0)
                .then(|| round_to(self.role("revision") as f64 / implementations as f64, 2)),
            duration_s: round_to(self.seconds, 1),
            states: known_first(&ASSIGNMENT_STATES, &self.states),
            failures: self.failures.values().sum(),
            failures_by_cause: self.failures.clone(),
            reviews: self.reviews.clone(),
            user: UserMetrics {
                evaluations: self.user_evaluations,
                corrections: within_i64(self.corrections, "correcciones")?,
                interventions: within_i64(self.interventions, "intervenciones_humanas")?,
            },
        })
    }
}

pub fn flow_metrics(
    context: &CommandContext,
    filter: FlowFilter,
) -> Result<FlowReport, QueryError> {
    let rows = History::read_snapshot(&context.files.history, |history| {
        history.flow(
            filter.since.map(|day| day.to_string()).as_deref(),
            filter.until.map(|day| day.to_string()).as_deref(),
            filter.execution.as_deref(),
        )
    })?
    .unwrap_or_default();
    let executions: Vec<ExecutionRow> = typed(rows.executions)?;
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let mut total = Tally::default();
    for group in typed::<AssignmentGroup>(rows.assignments)? {
        total.add_assignments(&group);
        tallies
            .entry(group.ejecucion_id.clone())
            .or_default()
            .add_assignments(&group);
    }
    for group in typed::<EvaluationGroup>(rows.evaluations)? {
        total.add_evaluations(&group);
        tallies
            .entry(group.ejecucion_id.clone())
            .or_default()
            .add_evaluations(&group);
    }
    let authorized_launches = rows
        .authorizations
        .iter()
        .map(|(_, authorization)| authorization.launches)
        .sum();
    let mut authorizations: BTreeMap<String, Vec<RegisteredAuthorization>> = BTreeMap::new();
    for (execution, authorization) in rows.authorizations {
        authorizations
            .entry(execution)
            .or_default()
            .push(authorization);
    }
    let executions: Vec<ExecutionMetrics> = executions
        .into_iter()
        .map(|execution| {
            Ok(ExecutionMetrics {
                metrics: tallies
                    .get(&execution.id)
                    .map_or_else(|| Tally::default().metrics(), Tally::metrics)?,
                authorizations: authorizations.remove(&execution.id).unwrap_or_default(),
                id: execution.id,
                date: execution.fecha,
                state: execution.estado,
            })
        })
        .collect::<Result<_, QueryError>>()?;
    let count = |included: fn(&FlowMetrics) -> bool| {
        executions
            .iter()
            .filter(|execution| included(&execution.metrics))
            .count()
    };
    Ok(FlowReport {
        total: FlowTotal {
            executions: executions.len(),
            with_assignments: count(|metrics| metrics.assignments > 0),
            with_integrator: count(|metrics| metrics.by_role["integracion"] != 0),
            metrics: total.metrics()?,
            authorized_launches,
        },
        filter,
        executions,
    })
}

fn is_zero(value: &i64) -> bool {
    *value == 0
}

fn within_i64(total: i128, field: &str) -> Result<i64, QueryError> {
    i64::try_from(total).map_err(|_| {
        QueryError::Invalid(format!(
            "la suma de {field} del histórico no cabe en un entero de 64 bits"
        ))
    })
}

fn day(flag: &str, text: &str) -> Result<NaiveDate, QueryError> {
    let shaped = text.len() == DAY_SHAPE.len()
        && text.bytes().zip(DAY_SHAPE.bytes()).all(|(byte, shape)| {
            if shape == b'-' {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });
    shaped
        .then(|| NaiveDate::parse_from_str(text, DAY_FORMAT).ok())
        .flatten()
        .ok_or_else(|| {
            QueryError::Rejected(format!(
                "{flag} debe ser un día AAAA-MM-DD válido; se recibió '{text}'"
            ))
        })
}

fn known_first(known: &[&str], counts: &BTreeMap<String, i64>) -> Map<String, Value> {
    let mut ordered: Map<String, Value> = known
        .iter()
        .map(|&key| {
            (
                key.to_owned(),
                counts.get(key).copied().unwrap_or_default().into(),
            )
        })
        .collect();
    for (key, count) in counts {
        ordered
            .entry(key.clone())
            .or_insert_with(|| (*count).into());
    }
    ordered
}
