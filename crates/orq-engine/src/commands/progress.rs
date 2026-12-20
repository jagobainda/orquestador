use chrono::Utc;
use orq_core::progress::{ProgressInput, ProgressReport, calculate_progress};
use serde_json::Value;

use super::context::CommandContext;
use super::{CommandError, plan};
use crate::store::history::History;

pub fn progress(
    context: &CommandContext,
    plan_value: &Value,
    execution: &str,
) -> Result<ProgressReport, CommandError> {
    let plan = plan::parse(plan_value)?;
    let snapshot = History::read_snapshot(&context.files.history, |history| {
        history.progress_snapshot(execution)
    })?
    .flatten()
    .ok_or_else(|| CommandError::Rejected(format!("no existe la ejecución {execution}")))?;
    Ok(calculate_progress(&ProgressInput {
        execution,
        execution_state: &snapshot.execution_state,
        plan: &plan,
        tasks: &snapshot.tasks,
        attempts: &snapshot.attempts,
        samples: &snapshot.samples,
        now: Utc::now(),
    }))
}
