use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::selection::null_or_default;
use crate::text::{boolean_flag, one_line, quoted_list};

const READ_ONLY: &str = "solo_lectura";
const TASK_STATES: [&str; 7] = [
    "pendiente",
    "lanzado",
    "en_curso",
    "terminado",
    "fallido",
    "timeout",
    "cancelado",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(rename = "tareas", default, deserialize_with = "null_or_default")]
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    #[serde(rename = "fase", default)]
    pub phase: Option<String>,
    #[serde(rename = "estado", default)]
    pub state: Option<String>,
    #[serde(rename = "archivos", default)]
    pub files: Vec<String>,
    #[serde(rename = "solo_lectura", default, deserialize_with = "null_or_default")]
    pub read_only: bool,
    #[serde(rename = "reasignada_desde", default)]
    pub reassigned_from: Option<String>,
    #[serde(rename = "sesion", default)]
    pub session: Option<String>,
    #[serde(rename = "modelo", default)]
    pub model: Option<String>,
    #[serde(
        rename = "complejidad",
        default,
        deserialize_with = "optional_complexity"
    )]
    pub complexity: Option<u8>,
}

fn optional_complexity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<u8>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value
        .as_i64()
        .filter(|complexity| (1..=5).contains(complexity))
        .map(|complexity| complexity as u8))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanValidation {
    #[serde(rename = "errores")]
    pub errors: Vec<String>,
    #[serde(rename = "avisos")]
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("plan: falta 'id' en una tarea")]
    MissingTaskId,
    #[error("plan: {0}")]
    InvalidFlag(String),
    #[error("plan: JSON o estructura no válida en línea {line}, columna {column}")]
    InvalidDocument { line: usize, column: usize },
}

impl Plan {
    pub fn from_text(text: &str) -> Result<Self, PlanError> {
        serde_json::from_str(text).map_err(|error| {
            serde_json::from_str::<Value>(text)
                .ok()
                .and_then(|document| first_task_error(&document))
                .unwrap_or(PlanError::InvalidDocument {
                    line: error.line(),
                    column: error.column(),
                })
        })
    }

    pub fn validate_task_states(&self) -> Result<(), String> {
        for task in &self.tasks {
            if let Some(state) = task.state.as_deref()
                && !TASK_STATES.contains(&state)
            {
                return Err(format!(
                    "plan: tarea {}: estado desconocido '{}'; estados válidos: {}",
                    one_line(&task.id, 80),
                    one_line(state, 80),
                    quoted_list(TASK_STATES)
                ));
            }
        }
        Ok(())
    }
}

fn first_task_error(document: &Value) -> Option<PlanError> {
    let tasks = match document {
        Value::Array(fields) => fields.first(),
        _ => document.get("tareas"),
    }?
    .as_array()?;
    let failing = tasks.iter().find(|task| !is_task(task))?;
    match failing {
        Value::Object(fields) => object_task_error(fields),
        Value::Array(items) => positional_task_error(items),
        _ => None,
    }
}

fn object_task_error(fields: &Map<String, Value>) -> Option<PlanError> {
    let failing = fields
        .iter()
        .find(|(key, value)| !is_task(&task_with(key, (*value).clone())));
    match failing {
        Some((key, value)) => read_only_error(is_task(&task_with(key, Value::Bool(false))), value),
        None => (!fields.contains_key("id")).then_some(PlanError::MissingTaskId),
    }
}

fn task_with(key: &str, value: Value) -> Value {
    let mut task = Map::from_iter([("id".to_owned(), Value::from(""))]);
    task.insert(key.to_owned(), value);
    Value::Object(task)
}

fn positional_task_error(items: &[Value]) -> Option<PlanError> {
    for (index, value) in items.iter().enumerate() {
        let mut prefix = items[..=index].to_vec();
        if !is_task(&Value::Array(prefix.clone())) {
            prefix[index] = Value::Bool(false);
            return read_only_error(is_task(&Value::Array(prefix)), value);
        }
    }
    None
}

fn read_only_error(only_the_boolean_failed: bool, value: &Value) -> Option<PlanError> {
    if !only_the_boolean_failed {
        return None;
    }
    boolean_flag(value, READ_ONLY)
        .err()
        .map(PlanError::InvalidFlag)
}

fn is_task(value: &Value) -> bool {
    Task::deserialize(value).is_ok()
}

pub fn validate_plan(plan: &Plan) -> PlanValidation {
    let mut result = PlanValidation::default();
    let by_id: HashMap<_, _> = plan
        .tasks
        .iter()
        .map(|task| (task.id.as_str(), task))
        .collect();
    for task in &plan.tasks {
        check_task(task, &by_id, &mut result.errors);
    }

    check_overlaps(&plan.tasks, &mut result.errors);
    check_integration(&plan.tasks, &mut result.errors);
    check_reviews(&plan.tasks, &mut result);
    result
}

fn check_task(task: &Task, by_id: &HashMap<&str, &Task>, errors: &mut Vec<String>) {
    let id = &task.id;
    for file in &task.files {
        if file.contains(['*', '?']) {
            errors.push(format!(
                "{id}: '{file}' usa comodines; enumera los archivos propios"
            ));
        }
    }
    if let Some(phase @ ("exploracion" | "revision")) = task.phase.as_deref() {
        if !task.read_only {
            errors.push(format!("{id}: {phase} debe ser de solo lectura"));
        }
        if !task.files.is_empty() {
            errors.push(format!("{id}: {phase} no posee archivos del producto"));
        }
    }
    if let Some(previous) = task.reassigned_from.as_deref().filter(|id| !id.is_empty())
        && (task.writing() || task.state.as_deref() == Some("pendiente"))
        && !by_id.get(previous).is_some_and(|task| task.terminal())
    {
        errors.push(format!(
            "{id}: relevo de {previous} antes de confirmar que el escritor anterior terminó"
        ));
    }
}

fn check_overlaps(tasks: &[Task], errors: &mut Vec<String>) {
    let writers: Vec<_> = tasks
        .iter()
        .filter(|task| task.writing() && !task.read_only)
        .map(|task| {
            let paths = task
                .files
                .iter()
                .map(|file| (file, normalize(file)))
                .collect::<Vec<_>>();
            (&task.id, paths)
        })
        .collect();

    for (index, (left_id, left_files)) in writers.iter().enumerate() {
        for (right_id, right_files) in &writers[index + 1..] {
            for (left_file, left_path) in left_files {
                for (right_file, right_path) in right_files {
                    if left_path.starts_with(right_path) || right_path.starts_with(left_path) {
                        errors.push(format!("{left_id} y {right_id} escriben a la vez sobre '{left_file}' / '{right_file}'"));
                    }
                }
            }
        }
    }
}

fn check_integration(tasks: &[Task], errors: &mut Vec<String>) {
    let integrators: Vec<_> = tasks
        .iter()
        .filter(|task| task.phase.as_deref() == Some("integracion") && task.writing())
        .collect();
    if integrators.len() > 1 {
        errors.push("más de un integrador activo: la integración es serial".into());
    }
    let mut live_tracks = tasks
        .iter()
        .filter(|task| task.phase.as_deref() == Some("pistas") && !task.terminal())
        .map(|task| task.id.as_str())
        .peekable();
    if live_tracks.peek().is_some() {
        let ids = quoted_list(live_tracks);
        for integrator in integrators {
            errors.push(format!(
                "{}: integración iniciada con escritores sin terminar: {ids}",
                integrator.id
            ));
        }
    }
}

fn check_reviews(tasks: &[Task], result: &mut PlanValidation) {
    let authors: Vec<_> = tasks
        .iter()
        .filter(|task| matches!(task.phase.as_deref(), Some("pistas" | "integracion")))
        .collect();
    let sessions: HashSet<_> = authors
        .iter()
        .filter_map(|task| task.session.as_deref())
        .filter(|session| !session.is_empty())
        .collect();
    let models: HashSet<_> = authors.iter().map(|task| task.model.as_deref()).collect();
    for review in tasks
        .iter()
        .filter(|task| task.phase.as_deref() == Some("revision"))
    {
        if review
            .session
            .as_deref()
            .is_some_and(|session| sessions.contains(session))
        {
            result.errors.push(format!(
                "{}: el revisor reutiliza la sesión de un autor",
                review.id
            ));
        }
        if models.contains(&review.model.as_deref()) {
            result.warnings.push(format!("{}: mismo modelo que un autor; sesión nueva obligatoria y, si hay cuota, preferir otro proveedor", review.id));
        }
    }
}

fn normalize(path: &str) -> Vec<String> {
    let path = path.replace('\\', "/").to_lowercase();
    let path = path
        .strip_prefix("./")
        .unwrap_or(&path)
        .trim_end_matches('/');
    let root = if path.starts_with("//") && !path.starts_with("///") {
        "//"
    } else if path.starts_with('/') {
        "/"
    } else {
        ""
    };
    std::iter::once(root)
        .chain(path.split('/').filter(|part| !matches!(*part, "" | ".")))
        .map(str::to_owned)
        .collect()
}

impl Task {
    fn writing(&self) -> bool {
        matches!(self.state.as_deref(), Some("lanzado" | "en_curso"))
    }

    fn terminal(&self) -> bool {
        matches!(
            self.state.as_deref(),
            Some("terminado" | "fallido" | "timeout" | "cancelado")
        )
    }
}
