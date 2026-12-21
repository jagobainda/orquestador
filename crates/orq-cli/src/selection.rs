use std::fmt::Write;

use orq_core::selection::{FailedModel, ForcedChoice, RegisteredAuthorization, SelectionResult};
use orq_engine::commands::context::CommandContext;
use orq_engine::commands::models;
use orq_engine::commands::record::record_assignment;
use orq_engine::selection_queries::{self as queries, FlowFilter, FlowMetrics, SelectionRequest};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::args::{HistoryArgs, MetricsArgs, ModelAction, ModelArgs, SelectArgs, StatsArgs};
use crate::context::read_json_argument;
use crate::error::CliError;
use crate::output::{print_json, print_text, table};

const STATS_COLUMNS: [&str; 13] = [
    "proveedor",
    "modelo",
    "version",
    "categoria",
    "tareas",
    "n_eff",
    "media",
    "lcb",
    "fiabilidad",
    "complejidad_media",
    "contradicciones",
    "fallos_operativos",
    "duracion_mediana_s",
];
const STATS_NOTE: &str = "media/lcb: puntuación 0-1 y cota inferior al 95 %. n_eff < min_muestras = evidencia insuficiente.";
const HISTORY_COLUMNS: [&str; 13] = [
    "id",
    "ejecucion_id",
    "tarea_id",
    "intento",
    "proveedor",
    "modelo",
    "esfuerzo",
    "estado",
    "causa_fallo",
    "exploracion",
    "confianza",
    "evaluaciones",
    "motivo",
];
const METRICS_COLUMNS: [&str; 14] = [
    "ejecucion",
    "fecha",
    "asign",
    "expl",
    "impl",
    "integ",
    "rev",
    "rev/impl",
    "dur_s",
    "fallos",
    "rev_eval",
    "rev_probl",
    "correc",
    "interv",
];
const SUMMARY_STATES: [&str; 5] = ["terminado", "fallido", "timeout", "cancelado", "lanzado"];
const REGISTERED_COLUMNS: [&str; 7] = [
    "proveedor",
    "modelo",
    "version_modelo",
    "estado",
    "fecha",
    "origen",
    "motivo",
];
const PENDING_COLUMNS: [&str; 5] = ["ref", "version", "gama", "esfuerzo", "cuota"];

pub fn select(context: &CommandContext, args: &SelectArgs) -> Result<(), CliError> {
    let Value::Object(mut task) = read_json_argument(&args.task, "--tarea")? else {
        return Err(CliError::runtime("error: --tarea debe ser un objeto JSON"));
    };
    if args.unsandboxed_authorized {
        task.insert("sin_sandbox_autorizado".into(), true.into());
    }
    let execution = non_empty(args.execution.as_deref());
    if args.assign && execution.is_none() {
        return Err(CliError::rejected("error: --asignar necesita --ejecucion"));
    }
    if args.record && execution.is_none() {
        return Err(CliError::runtime("--registrar necesita --ejecucion"));
    }
    let failure = non_empty(args.failure.as_deref())
        .map(parse_failure)
        .transpose()?;
    let authors: Vec<String> = args
        .authors
        .iter()
        .flat_map(|authors| authors.split(','))
        .filter(|author| !author.is_empty())
        .map(str::to_owned)
        .collect();
    let excluded: Vec<String> = args
        .exclude
        .iter()
        .flat_map(|item| item.split(','))
        .map(str::trim)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned)
        .collect();
    let mut result = queries::select_task(
        context,
        SelectionRequest {
            task: &task,
            capacity: queries::read_capacity(args.capacity.as_deref())?,
            execution,
            authors: &authors,
            excluded: &excluded,
            failure: failure.as_ref(),
            forced: args
                .force
                .as_deref()
                .zip(args.force_reason.as_deref())
                .map(|(reference, reason)| ForcedChoice { reference, reason }),
            exploration: !args.no_exploration,
            record: args.record || args.assign,
        },
    )?;
    if !args.detail {
        result.compact_candidates();
    }
    if let Some(execution) = execution.filter(|_| args.assign) {
        return print_json(&assign_selection(context, execution, &result)?);
    }
    print_json(&result)
}

#[derive(Serialize)]
struct AssignedSelection<'a> {
    #[serde(flatten)]
    selection: &'a SelectionResult,
    #[serde(rename = "asignacion_id")]
    assignment_id: Option<i64>,
    #[serde(rename = "motivo_sin_asignar", skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

fn assign_selection<'a>(
    context: &CommandContext,
    execution: &str,
    selection: &'a SelectionResult,
) -> Result<AssignedSelection<'a>, CliError> {
    let (assignment_id, reason) = match (
        selection.action.as_str(),
        selection.chosen.as_ref(),
        selection.requires_launch_confirmation,
        selection.requires_user_authorization,
    ) {
        ("delegar", Some(chosen), false, false) => {
            let data = Map::from_iter([
                ("ejecucion_id".into(), execution.into()),
                ("tarea_id".into(), json!(selection.task)),
                ("proveedor".into(), json!(chosen.provider)),
                ("modelo".into(), json!(chosen.model)),
                ("adaptador".into(), json!(chosen.adapter)),
                ("esfuerzo".into(), json!(chosen.effort)),
                ("seleccion_id".into(), json!(selection.selection_id)),
                ("exploracion".into(), selection.exploration.into()),
            ]);
            let mut history = context.write_history()?;
            let relies_on_authorization = selection.authorization_id.is_some();
            (
                Some(record_assignment(
                    context,
                    &mut history,
                    data,
                    relies_on_authorization,
                )?),
                None,
            )
        }
        ("delegar", _, true, _) => (None, Some("confirmación por lanzamiento pendiente")),
        ("delegar", _, _, true) => (None, Some("autorización de primera prueba pendiente")),
        _ => (None, Some("la acción no es delegar")),
    };
    Ok(AssignedSelection {
        selection,
        assignment_id,
        reason,
    })
}

fn parse_failure(failure: &str) -> Result<FailedModel, CliError> {
    let (reference, cause) = failure.rsplit_once(':').ok_or_else(|| {
        CliError::runtime("error: --fallo debe tener la forma proveedor/modelo:causa")
    })?;
    Ok(FailedModel {
        reference: reference.to_owned(),
        cause: cause.to_owned(),
    })
}

pub fn stats(context: &CommandContext, args: &StatsArgs) -> Result<(), CliError> {
    let rows = queries::model_statistics(
        context,
        args.provider.as_deref(),
        args.model.as_deref(),
        args.category.as_deref(),
    )?;
    if args.json {
        return print_json(&rows);
    }
    print_text(&format!(
        "{}\n\n{STATS_NOTE}",
        table(&rows, &STATS_COLUMNS)?
    ))
}

pub fn history(context: &CommandContext, args: &HistoryArgs) -> Result<(), CliError> {
    let execution = args.execution.as_deref();
    let recent = queries::recent_assignments(context, args.last, execution)?;
    if args.json {
        return match execution {
            Some(_) => print_json(&ExecutionHistory {
                assignments: &recent.rows,
                authorizations: &recent.authorizations,
            }),
            None => print_json(&recent.rows),
        };
    }
    let mut columns = HISTORY_COLUMNS.to_vec();
    if recent
        .rows
        .iter()
        .any(|row| row.contains_key("autorizacion_id"))
        && let Some(exploration) = columns.iter().position(|column| *column == "exploracion")
    {
        columns.insert(exploration + 1, "autorizacion_id");
    }
    let mut text = table(&recent.rows, &columns)?;
    for authorization in &recent.authorizations {
        let _ = write!(text, "\n\n{}", authorization_line(authorization));
    }
    for warning in &recent.warnings {
        let _ = write!(text, "\n\nAVISO: {warning}");
    }
    print_text(&text)
}

#[derive(Serialize)]
struct ExecutionHistory<'a> {
    #[serde(rename = "asignaciones")]
    assignments: &'a [Map<String, Value>],
    #[serde(rename = "autorizaciones", skip_serializing_if = "<[_]>::is_empty")]
    authorizations: &'a [RegisteredAuthorization],
}

fn authorization_line(registered: &RegisteredAuthorization) -> String {
    let authorization = &registered.authorization;
    let scope = authorization
        .tasks
        .as_ref()
        .map_or_else(|| "toda la ejecución".to_owned(), |tasks| tasks.join(", "));
    let limit = authorization
        .max_launches
        .map(|limit| format!(" de {limit}"))
        .unwrap_or_default();
    format!(
        "autorización {}: {} para {scope}; lanzamientos: {}{limit}",
        registered.id, authorization.family, registered.launches
    )
}

pub fn metrics(context: &CommandContext, args: &MetricsArgs) -> Result<(), CliError> {
    let filter = FlowFilter::parse(
        args.since.as_deref(),
        args.until.as_deref(),
        args.execution.as_deref(),
    )?;
    let report = queries::flow_metrics(context, filter)?;
    if args.json {
        return print_json(&report);
    }
    if report.executions.is_empty() {
        return print_text(&table(&report.executions, &METRICS_COLUMNS)?);
    }
    let mut rows: Vec<Value> = report
        .executions
        .iter()
        .map(|execution| {
            let day = execution.date.get(..10).unwrap_or(&execution.date);
            metrics_row(&execution.id, day, &execution.metrics)
        })
        .collect();
    rows.push(metrics_row("TOTAL", "", &report.total.metrics));
    let total = &report.total;
    let states = SUMMARY_STATES
        .iter()
        .map(|state| {
            let count = total
                .metrics
                .states
                .get(*state)
                .and_then(Value::as_i64)
                .unwrap_or(0);
            format!("{state} {count}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let causes = total
        .metrics
        .failures_by_cause
        .iter()
        .map(|(cause, count)| format!("{cause} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let authorized = if total.authorized_launches > 0 {
        format!("\nlanzamientos autorizados: {}", total.authorized_launches)
    } else {
        String::new()
    };
    print_text(&format!(
        "{}\n\nejecuciones: {} (con asignaciones {}, con integrador {})\nestados: {states}\nfallos por causa: {}\nrevisiones con problemas: {} de {}\nevaluaciones del usuario: {}{authorized}",
        table(&rows, &METRICS_COLUMNS)?,
        total.executions,
        total.with_assignments,
        total.with_integrator,
        if causes.is_empty() {
            "ninguno"
        } else {
            &causes
        },
        total.metrics.reviews.with_problems,
        total.metrics.reviews.evaluated,
        total.metrics.user.evaluations,
    ))
}

fn metrics_row(execution: &str, day: &str, metrics: &FlowMetrics) -> Value {
    let role = |role: &str| {
        metrics
            .by_role
            .get(role)
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    json!({
        "ejecucion": execution,
        "fecha": day,
        "asign": metrics.assignments,
        "expl": role("exploracion"),
        "impl": role("implementacion"),
        "integ": role("integracion"),
        "rev": role("revision"),
        "rev/impl": metrics.reviews_per_implementation,
        "dur_s": metrics.duration_s,
        "fallos": metrics.failures,
        "rev_eval": metrics.reviews.evaluated,
        "rev_probl": metrics.reviews.with_problems,
        "correc": metrics.user.corrections,
        "interv": metrics.user.interventions,
    })
}

pub fn model(context: &CommandContext, args: &ModelArgs) -> Result<(), CliError> {
    match args.action {
        ModelAction::List => listing(
            &queries::registered_models(context)?,
            args.json,
            &REGISTERED_COLUMNS,
        ),
        ModelAction::Pending => {
            let capacity = queries::read_capacity(args.capacity.as_deref())?;
            let rows = queries::pending(
                context,
                &capacity,
                args.criticality.as_str(),
                args.provider.as_deref(),
            )?;
            listing(&rows, args.json, &PENDING_COLUMNS)
        }
        ModelAction::Authorize => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::authorize_model(
                context,
                provider,
                model,
                args.reason.as_deref(),
            )?)
        }
        ModelAction::Ban => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::ban_model(
                context,
                provider,
                model,
                args.reason.as_deref(),
                args.version_only,
            )?)
        }
        ModelAction::Equivalent => {
            let (provider, model) = model_reference(args)?;
            print_json(&models::equivalent(context, provider, model)?)
        }
        ModelAction::Unban => {
            let (provider, model) = model_reference(args)?;
            print_json(&queries::unban_model(context, provider, model)?)
        }
    }
}

fn model_reference(args: &ModelArgs) -> Result<(&str, &str), CliError> {
    non_empty(args.provider.as_deref())
        .zip(non_empty(args.model.as_deref()))
        .ok_or_else(|| CliError::runtime("--proveedor y --modelo son obligatorios"))
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

fn listing(rows: &[impl Serialize], json: bool, columns: &[&str]) -> Result<(), CliError> {
    if json {
        print_json(&rows)
    } else {
        print_text(&table(rows, columns)?)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use orq_engine::selection_queries::{ReviewMetrics, UserMetrics};
    use serde_json::Map;

    use super::*;

    #[test]
    fn metrics_row_defaults_missing_roles_to_zero_without_panicking() {
        let row = metrics_row(
            "E1",
            "2026-12-17",
            &FlowMetrics {
                assignments: 0,
                by_role: Map::new(),
                reviews_per_implementation: None,
                duration_s: 0.0,
                states: Map::new(),
                failures: 0,
                failures_by_cause: BTreeMap::new(),
                reviews: ReviewMetrics {
                    evaluated: 0,
                    with_problems: 0,
                },
                user: UserMetrics {
                    evaluations: 0,
                    corrections: 0,
                    interventions: 0,
                },
            },
        );
        assert_eq!(row["expl"], 0);
        assert_eq!(row["impl"], 0);
        assert_eq!(row["integ"], 0);
        assert_eq!(row["rev"], 0);
    }
}
