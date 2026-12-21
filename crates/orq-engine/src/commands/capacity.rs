use std::fs;
use std::path::Path;

use orq_core::config::find_model;
use serde_json::{Map, Value, json};

use super::CommandError;
use super::context::CommandContext;
use crate::store::config::write_atomic;

pub type CapacityDocument = Map<String, Value>;

pub(super) const ANTIGRAVITY_QUOTA_SOURCE: &str = "antigravity-usage";
pub(super) const UNSTARTED_WINDOW: &str = "sin_empezar";

pub fn read(path: Option<&Path>) -> Result<CapacityDocument, CommandError> {
    let Some(path) = path.filter(|path| path.exists()) else {
        return Ok(Map::new());
    };
    let invalid = |detail: String| {
        CommandError::Invalid(format!(
            "capacidad no válida en {}: {detail}",
            path.display()
        ))
    };
    let text = fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    match serde_json::from_str(&text).map_err(|error| invalid(error.to_string()))? {
        Value::Object(capacity) => Ok(capacity),
        _ => Err(invalid("se esperaba un objeto JSON".into())),
    }
}

pub fn write(path: &Path, capacity: &CapacityDocument) -> Result<(), CommandError> {
    let text = serde_json::to_string_pretty(capacity)?;
    Ok(write_atomic(path, text.as_bytes())?)
}

pub fn start(
    context: &CommandContext,
    orchestrator: &str,
    path: &Path,
) -> Result<CapacityDocument, CommandError> {
    let (provider, model) = orchestrator.split_once('/').ok_or_else(|| {
        CommandError::Invalid("--orquestador debe tener la forma proveedor/modelo".into())
    })?;
    find_model(&context.config, provider, model)?;
    let mut capacity = read(Some(path))?;
    capacity.insert(
        "orquestador".into(),
        json!({"proveedor": provider, "modelo": model}),
    );
    for budget in object(&mut capacity, "presupuestos")?.values_mut() {
        if budget["fuente"] == ANTIGRAVITY_QUOTA_SOURCE
            && let Some(windows) = budget.get_mut("ventanas").and_then(Value::as_array_mut)
        {
            windows
                .iter_mut()
                .filter_map(Value::as_object_mut)
                .for_each(flag_unstarted_window);
        }
    }
    object(&mut capacity, "modelos")?.insert(format!("{provider}/{model}"), "verificado".into());
    object(&mut capacity, "en_vuelo")?;
    write(path, &capacity)?;
    Ok(capacity)
}

pub(super) fn flag_unstarted_window(window: &mut Map<String, Value>) {
    if window.get("restante_pct").and_then(Value::as_f64) == Some(100.0)
        && window.get("reset") == Some(&Value::Null)
    {
        window.insert(UNSTARTED_WINDOW.into(), Value::Bool(true));
    }
}

pub(super) fn object<'a>(
    capacity: &'a mut CapacityDocument,
    key: &str,
) -> Result<&'a mut Map<String, Value>, CommandError> {
    capacity
        .entry(key)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| shape_error(key, "un objeto"))
}

pub(super) fn list<'a>(
    capacity: &'a mut CapacityDocument,
    key: &str,
) -> Result<&'a mut Vec<Value>, CommandError> {
    capacity
        .entry(key)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| shape_error(key, "una lista"))
}

fn shape_error(key: &str, expected: &str) -> CommandError {
    CommandError::Invalid(format!("capacidad no válida: '{key}' debe ser {expected}"))
}
