mod metrics;

use std::fs;
use std::path::Path;

use chrono::Utc;
use orq_core::config::{
    Config, LookupError, Policy, find_model, prohibition, validate_task_taxonomy,
};
use orq_core::secrets::contains_secret;
use orq_core::selection::{
    Attempt, Capacity, ExecutionMode, FailedModel, ForcedChoice, HistoricalAssignment, ModelState,
    PendingModel, PendingModelsInput, RegisteredAuthorization, SelectedModel, SelectionError,
    SelectionInput, SelectionOptions, SelectionResult, StatisticsRow, Task, pending_models,
    select_with_override, statistics,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::commands::{capacity::UNSTARTED_WINDOW, context::CommandContext};
use crate::store::history::{History, HistoryError, ModelDecision, RegisteredModel, Row};
use crate::supervisor::process::pid_is_alive;

pub use metrics::{
    ExecutionMetrics, FlowFilter, FlowMetrics, FlowReport, FlowTotal, ReviewMetrics, UserMetrics,
    flow_metrics,
};

const TASK_KEYS: [&str; 4] = ["criticidad", "categorias", "complejidad", "rol"];

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error(transparent)]
    Selection(#[from] SelectionError),
    #[error(transparent)]
    Lookup(#[from] LookupError),
    #[error("{0}")]
    Rejected(String),
    #[error("{0}")]
    Invalid(String),
}

pub struct SelectionRequest<'a> {
    pub task: &'a Row,
    pub capacity: Capacity,
    pub execution: Option<&'a str>,
    pub authors: &'a [String],
    pub excluded: &'a [String],
    pub failure: Option<&'a FailedModel>,
    pub forced: Option<ForcedChoice<'a>>,
    pub exploration: bool,
    pub record: bool,
}

pub struct RecentAssignments {
    pub rows: Vec<Row>,
    pub warnings: Vec<String>,
    pub authorizations: Vec<RegisteredAuthorization>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnbanOutcome {
    #[serde(rename = "proveedor")]
    pub provider: String,
    #[serde(rename = "modelo")]
    pub model: String,
    #[serde(rename = "desbaneados")]
    pub removed: usize,
}

#[derive(Deserialize)]
struct OpenAssignment {
    id: i64,
    ejecucion_id: String,
    tarea_id: String,
    proveedor: String,
    modelo: String,
    pid: Option<i64>,
}

pub fn read_capacity(path: Option<&Path>) -> Result<Capacity, QueryError> {
    let Some(path) = path.filter(|path| path.exists()) else {
        return Ok(Capacity::default());
    };
    let invalid = |detail: String| {
        QueryError::Invalid(format!(
            "capacidad no válida en {}: {detail}",
            path.display()
        ))
    };
    let text = fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    serde_json::from_str(&text).map_err(|error| invalid(error.to_string()))
}

pub fn select_task(
    context: &CommandContext,
    request: SelectionRequest<'_>,
) -> Result<SelectionResult, QueryError> {
    for key in TASK_KEYS {
        task_key(request.task, key)?;
    }
    validate_task_taxonomy(
        &context.policy.taxonomy,
        &request.task["categorias"],
        request.task.get("subcategoria").unwrap_or(&Value::Null),
    )
    .map_err(QueryError::Rejected)?;
    let task = parse_task(request.task)?;
    let forced = request
        .forced
        .map(|forced| {
            if forced.reason.trim().is_empty() || forced.reason.chars().count() > 200 {
                return Err(QueryError::Rejected(
                    "el motivo debe tener entre 1 y 200 caracteres".into(),
                ));
            }
            if forced.reason.chars().any(char::is_control) {
                return Err(QueryError::Rejected(
                    "el motivo debe ser una sola línea sin caracteres de control".into(),
                ));
            }
            if contains_secret(forced.reason) {
                return Err(QueryError::Rejected(
                    "el motivo parece contener un secreto".into(),
                ));
            }
            let (provider, model) = forced
                .reference
                .split_once('/')
                .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
                .ok_or_else(|| {
                    QueryError::Rejected("--forzar debe tener la forma proveedor/modelo".into())
                })?;
            let model = find_model(&context.config, provider, model)?;
            Ok::<_, QueryError>((format!("{provider}/{}", model.id), forced.reason))
        })
        .transpose()?;
    let mut history = if request.record {
        Some(context.write_history()?)
    } else {
        context.read_history()?
    };
    let open: Vec<OpenAssignment> = typed(query_rows(history.as_ref(), |history| {
        history.in_flight_detail(request.execution)
    })?)?;
    let mut capacity = request.capacity;
    let mut prior_explorations = None;
    let mut attempts: Vec<Attempt> = Vec::new();
    if let Some(execution) = request.execution {
        let task_id = task_key(request.task, "id")?;
        capacity.merge_in_flight(
            &context.config,
            open.iter()
                .map(|assignment| (assignment.proveedor.as_str(), assignment.modelo.as_str())),
        );
        prior_explorations = request
            .exploration
            .then(|| explorations(history.as_ref(), execution))
            .transpose()?;
        attempts = typed(query_rows(history.as_ref(), |history| {
            history.attempts(execution, task_id)
        })?)?;
        attempts.retain(|attempt| !attempt.is_pause_cut());
    }
    let night_execution = match (request.execution, history.as_ref()) {
        (Some(execution), Some(history)) => {
            (history.execution_mode(execution)? == Some(ExecutionMode::Night)).then_some(execution)
        }
        _ => None,
    };
    let installed_families = night_execution
        .map(|_| context.installed_families())
        .transpose()
        .map_err(QueryError::Rejected)?;
    let authorizations = match (request.execution, history.as_ref()) {
        (Some(execution), Some(history)) => history.execution_authorizations(execution)?,
        _ => Vec::new(),
    };
    let assignments = assignments(history.as_ref(), None, None)?;
    let state = model_state(history.as_ref())?;
    let descriptors = context.descriptors();
    let mut result = select_with_override(
        SelectionInput {
            config: &context.config,
            policy: &context.policy,
            task: &task,
            capacity: &capacity,
            descriptors: &descriptors,
            history: &assignments,
            options: SelectionOptions {
                authors: request.authors,
                excluded: request.excluded,
                failure: request.failure,
                prior_explorations: prior_explorations.as_deref(),
                attempts: &attempts,
                model_state: Some(&state),
                night_execution,
                installed_families: installed_families.as_ref(),
                authorizations: &authorizations,
            },
            now: Utc::now(),
        },
        forced
            .as_ref()
            .map(|(reference, reason)| ForcedChoice { reference, reason }),
    )
    .map_err(|error| match error {
        SelectionError::Rejected(reason) => QueryError::Rejected(reason),
        error => error.into(),
    })?;
    let mut warnings = orphan_warnings(&open);
    if let Some(chosen) = &result.chosen {
        warnings.extend(unstarted_window_warnings(
            &context.config,
            &capacity,
            chosen,
        ));
    }
    result = result.with_warnings(warnings);
    if let (Some(history), Some(execution)) = (
        history.as_mut().filter(|_| request.record),
        request.execution,
    ) {
        result.selection_id = Some(record_selection(
            history,
            &context.policy,
            execution,
            request.task,
            &result,
            request.forced.is_some(),
        )?);
    }
    Ok(result)
}

fn unstarted_window_warnings(
    config: &Config,
    capacity: &Capacity,
    chosen: &SelectedModel,
) -> Vec<String> {
    let Ok(model) = find_model(config, &chosen.provider, &chosen.model) else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    for budget in &model.budgets {
        let windows = capacity
            .budgets
            .get(budget)
            .and_then(|observation| observation.windows.as_array());
        for window in windows.into_iter().flatten() {
            if window[UNSTARTED_WINDOW] == true
                && let Some(meter) = window["id"].as_str()
            {
                warnings.push(format!(
                    "el presupuesto {budget} tiene una ventana sin empezar en el medidor {meter}"
                ));
            }
        }
    }
    warnings
}

pub fn model_statistics(
    context: &CommandContext,
    provider: Option<&str>,
    model: Option<&str>,
    category: Option<&str>,
) -> Result<Vec<StatisticsRow>, QueryError> {
    let history = context.read_history()?;
    let assignments = assignments(history.as_ref(), provider, model)?;
    Ok(statistics(
        &assignments,
        &context.policy,
        category,
        Utc::now(),
    )?)
}

pub fn recent_assignments(
    context: &CommandContext,
    limit: i64,
    execution: Option<&str>,
) -> Result<RecentAssignments, QueryError> {
    let history = context.read_history()?;
    let mut rows = query_rows(history.as_ref(), |history| {
        history.history(limit, execution)
    })?;
    for row in &mut rows {
        if row["estado"] == "lanzado"
            && let Some(pid) = row["pid"].as_i64().filter(|&pid| pid != 0)
        {
            row.insert("proceso_vivo".into(), process_alive(pid).into());
        }
    }
    let open: Vec<OpenAssignment> = typed(query_rows(history.as_ref(), |history| {
        history.in_flight_detail(execution)
    })?)?;
    let authorizations = match (history.as_ref(), execution) {
        (Some(history), Some(execution)) => history.execution_authorizations(execution)?,
        _ => Vec::new(),
    };
    Ok(RecentAssignments {
        rows,
        warnings: orphan_warnings(&open),
        authorizations,
    })
}

pub fn registered_models(context: &CommandContext) -> Result<Vec<RegisteredModel>, QueryError> {
    Ok(context
        .read_history()?
        .map(|history| history.registered_models())
        .transpose()?
        .unwrap_or_default())
}

pub fn pending(
    context: &CommandContext,
    capacity: &Capacity,
    criticality: &str,
    provider: Option<&str>,
) -> Result<Vec<PendingModel>, QueryError> {
    let state = model_state(context.read_history()?.as_ref())?;
    let descriptors = context.descriptors();
    Ok(pending_models(PendingModelsInput {
        config: &context.config,
        policy: &context.policy,
        state: &state,
        capacity,
        descriptors: &descriptors,
        criticality,
        provider_filter: provider,
        now: Utc::now(),
    })?)
}

pub fn authorize_model(
    context: &CommandContext,
    provider: &str,
    model: &str,
    reason: Option<&str>,
) -> Result<ModelDecision, QueryError> {
    let (id, version) = configured_model(&context.config, provider, model)?;
    if let Some(prohibited) =
        prohibition(&context.policy, provider, &id).filter(|reason| !reason.is_empty())
    {
        return Err(QueryError::Rejected(format!(
            "{provider}/{id} está prohibido por política: {prohibited}"
        )));
    }
    Ok(context
        .write_history()?
        .authorize_model(provider, &id, &version, reason, false)?)
}

pub fn ban_model(
    context: &CommandContext,
    provider: &str,
    model: &str,
    reason: Option<&str>,
    version_only: bool,
) -> Result<ModelDecision, QueryError> {
    let (id, version) = known_or_given(&context.config, provider, model);
    let version = if version_only { version } else { String::new() };
    Ok(context
        .write_history()?
        .ban_model(provider, &id, &version, reason)?)
}

pub fn unban_model(
    context: &CommandContext,
    provider: &str,
    model: &str,
) -> Result<UnbanOutcome, QueryError> {
    let (id, _) = known_or_given(&context.config, provider, model);
    let removed = context.write_history()?.unban_model(provider, &id)?;
    Ok(UnbanOutcome {
        provider: provider.to_owned(),
        model: id,
        removed,
    })
}

fn parse_task(task: &Row) -> Result<Task, QueryError> {
    serde_json::from_value(Value::Object(task.clone()))
        .map_err(|error| QueryError::Invalid(format!("tarea no válida: {error}")))
}

fn task_key<'a>(task: &'a Row, key: &str) -> Result<&'a Value, SelectionError> {
    task.get(key)
        .ok_or_else(|| SelectionError::MissingKey(key.into()))
}

fn record_selection(
    history: &mut History,
    policy: &Policy,
    execution: &str,
    task: &Row,
    result: &SelectionResult,
    forced: bool,
) -> Result<i64, HistoryError> {
    let mut row = task.clone();
    row.insert("ejecucion_id".into(), execution.into());
    let result: Row = serde_json::from_value(serde_json::to_value(result)?)?;
    history.record_task_selection(&row, &policy.taxonomy, execution, &result, !forced)
}

fn configured_model(
    config: &Config,
    provider: &str,
    model: &str,
) -> Result<(String, String), LookupError> {
    find_model(config, provider, model).map(|model| {
        (
            model.id.clone(),
            model.version.as_str().unwrap_or_default().to_owned(),
        )
    })
}

fn known_or_given(config: &Config, provider: &str, model: &str) -> (String, String) {
    configured_model(config, provider, model).unwrap_or_else(|_| (model.to_owned(), String::new()))
}

fn query_rows(
    history: Option<&History>,
    query: impl FnOnce(&History) -> Result<Vec<Row>, HistoryError>,
) -> Result<Vec<Row>, HistoryError> {
    history.map_or(Ok(Vec::new()), query)
}

fn typed<T: DeserializeOwned>(rows: Vec<Row>) -> Result<Vec<T>, HistoryError> {
    rows.into_iter()
        .map(|row| Ok(serde_json::from_value(Value::Object(row))?))
        .collect()
}

fn assignments(
    history: Option<&History>,
    provider: Option<&str>,
    model: Option<&str>,
) -> Result<Vec<HistoricalAssignment>, HistoryError> {
    typed(query_rows(history, |history| {
        history.assignments_with_evaluations(provider, model)
    })?)
}

fn explorations(history: Option<&History>, execution: &str) -> Result<Vec<bool>, HistoryError> {
    history.map_or(Ok(Vec::new()), |history| {
        history.execution_explorations(execution)
    })
}

fn model_state(history: Option<&History>) -> Result<ModelState, HistoryError> {
    history.map_or(Ok(ModelState::default()), |history| {
        history.model_states().map(ModelState::from)
    })
}

fn orphan_warnings(open: &[OpenAssignment]) -> Vec<String> {
    open.iter()
        .filter_map(|assignment| {
            let pid = assignment.pid.filter(|&pid| pid != 0)?;
            (!process_alive(pid)).then(|| {
                format!(
                    "asignación #{} ({}/{}, {}/{}, pid {pid}) sigue en estado 'lanzado' pero su proceso ya no existe; ciérrala con 'registrar cierre'",
                    assignment.id,
                    assignment.ejecucion_id,
                    assignment.tarea_id,
                    assignment.proveedor,
                    assignment.modelo,
                )
            })
        })
        .collect()
}

fn process_alive(pid: i64) -> bool {
    u32::try_from(pid).is_ok_and(pid_is_alive)
}
