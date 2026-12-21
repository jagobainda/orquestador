use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::text::{invalid_type, non_empty_str};

const FIELD: &str = "ejecucion.autorizaciones";
const KEYS: [&str; 3] = ["familia", "tareas", "max_lanzamientos"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Authorization {
    #[serde(rename = "familia")]
    pub family: String,
    #[serde(rename = "tareas")]
    pub tasks: Option<Vec<String>>,
    #[serde(rename = "max_lanzamientos")]
    pub max_launches: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegisteredAuthorization {
    pub id: i64,
    #[serde(flatten)]
    pub authorization: Authorization,
    #[serde(rename = "lanzamientos")]
    pub launches: i64,
}

impl RegisteredAuthorization {
    pub fn held_by_assignment(id: i64, family: String) -> Self {
        Self {
            id,
            authorization: Authorization {
                family,
                tasks: None,
                max_launches: None,
            },
            launches: 0,
        }
    }

    pub fn covers_task(&self, task: Option<&str>) -> bool {
        match &self.authorization.tasks {
            None => true,
            Some(tasks) => task.is_some_and(|task| tasks.iter().any(|item| item == task)),
        }
    }

    pub fn is_exhausted(&self) -> bool {
        self.authorization
            .max_launches
            .is_some_and(|limit| self.launches >= limit)
    }
}

pub fn parse_authorizations(
    value: &Value,
    requires_confirmation: impl Fn(&str) -> bool,
) -> Result<Option<Vec<Authorization>>, String> {
    let items = match value {
        Value::Null => return Ok(None),
        Value::Array(items) => items,
        other => return Err(invalid_type(FIELD, other, "una lista")),
    };
    let mut authorizations: Vec<Authorization> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let path = format!("{FIELD}[{index}]");
        let authorization = parse_authorization(item, &path, &requires_confirmation)?;
        if authorizations
            .iter()
            .any(|existing| existing.family == authorization.family)
        {
            return Err(format!(
                "{path}.familia: {} ya tiene otra autorización en esta ejecución",
                authorization.family
            ));
        }
        authorizations.push(authorization);
    }
    authorizations.sort_by(|left, right| left.family.cmp(&right.family));
    Ok(Some(authorizations))
}

fn parse_authorization(
    item: &Value,
    path: &str,
    requires_confirmation: &impl Fn(&str) -> bool,
) -> Result<Authorization, String> {
    let fields = item
        .as_object()
        .ok_or_else(|| invalid_type(path, item, "un objeto"))?;
    if let Some(key) = fields.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("{path}.{key}: clave desconocida"));
    }
    let family = fields
        .get("familia")
        .and_then(non_empty_str)
        .ok_or_else(|| format!("{path}.familia es obligatoria"))?;
    if !requires_confirmation(family) {
        return Err(format!(
            "{path}.familia: {family} no requiere confirmación por lanzamiento"
        ));
    }
    let tasks = match fields.get("tareas").unwrap_or(&Value::Null) {
        Value::Null => None,
        tasks => Some(parse_tasks(tasks, &format!("{path}.tareas"))?),
    };
    let max_launches = match fields.get("max_lanzamientos").unwrap_or(&Value::Null) {
        Value::Null => None,
        limit => Some(limit.as_i64().filter(|limit| *limit >= 1).ok_or_else(|| {
            format!("{path}.max_lanzamientos: debe ser un entero mayor o igual que 1")
        })?),
    };
    Ok(Authorization {
        family: family.to_owned(),
        tasks,
        max_launches,
    })
}

fn parse_tasks(value: &Value, path: &str) -> Result<Vec<String>, String> {
    let invalid = || format!("{path}: debe ser una lista no vacía de IDs de tarea sin repetir");
    let items = value
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(invalid)?;
    let tasks = items
        .iter()
        .map(|item| non_empty_str(item).map(str::to_owned))
        .collect::<Option<BTreeSet<String>>>()
        .filter(|tasks| tasks.len() == items.len())
        .ok_or_else(invalid)?;
    Ok(tasks.into_iter().collect())
}
