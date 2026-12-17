use std::path::Path;
use std::thread;
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;

use super::CommandError;
use crate::store::config::ConfigStoreError;
use crate::store::history::History;
use crate::store::paths::DataRoot;
use crate::store::portable;
use crate::supervisor::power::KeepAwake;

const RUNNING: &str = "en_curso";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AwakeEnd {
    #[serde(rename = "fin_ejecucion")]
    ExecutionEnd,
    #[serde(rename = "max_horas")]
    MaxHours,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AwakeOutcome {
    #[serde(rename = "ejecucion")]
    pub execution: String,
    #[serde(rename = "motivo")]
    pub end: AwakeEnd,
    #[serde(rename = "despierto_s")]
    pub awake_s: i64,
}

pub struct AwakeRequest<'a> {
    pub root: &'a DataRoot,
    pub history: &'a Path,
    pub execution: &'a str,
    pub max: Duration,
    pub poll: Duration,
}

pub fn stay_awake(request: &AwakeRequest<'_>) -> Result<AwakeOutcome, CommandError> {
    let outcome = |end, awake_s| AwakeOutcome {
        execution: request.execution.to_owned(),
        end,
        awake_s,
    };
    let state = execution_state(request)?.ok_or_else(|| {
        CommandError::Rejected(format!("no existe la ejecución {}", request.execution))
    })?;
    if state != RUNNING {
        return Ok(outcome(AwakeEnd::ExecutionEnd, 0));
    }
    let _awake = KeepAwake::acquire().map_err(|error| {
        CommandError::Invalid(format!(
            "no se pudo impedir la suspensión del equipo: {error}"
        ))
    })?;
    let start = Utc::now();
    let end = loop {
        let elapsed = (Utc::now() - start).to_std().unwrap_or_default();
        match request.max.checked_sub(elapsed) {
            Some(left) if !left.is_zero() => thread::sleep(left.min(request.poll)),
            _ => break AwakeEnd::MaxHours,
        }
        if let Ok(state) = execution_state(request)
            && state.as_deref() != Some(RUNNING)
        {
            break AwakeEnd::ExecutionEnd;
        }
    };
    Ok(outcome(end, (Utc::now() - start).num_seconds().max(0)))
}

fn execution_state(request: &AwakeRequest<'_>) -> Result<Option<String>, CommandError> {
    let root = request.root;
    let _lock = root
        .holds(request.history)
        .then(|| portable::lock_shared(root))
        .transpose()
        .map_err(|source| ConfigStoreError::Io {
            path: root.data_lock(),
            source,
        })?;
    Ok(History::open_read(request.history)?
        .map(|history| history.execution_state(request.execution))
        .transpose()?
        .flatten())
}
