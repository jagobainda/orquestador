use orq_core::config::find_model;
use orq_core::selection::{
    ExecutionMode, LaunchGate, NightCandidate, night_mode_reason, night_mode_rejection,
};
use serde_json::Value;

use super::CommandError;
use super::context::CommandContext;
use crate::store::history::{History, Row};

pub(super) fn reject_night_launch(
    context: &CommandContext,
    history: Option<&History>,
    assignment: i64,
    candidate: &NightCandidate<'_>,
) -> Result<(), CommandError> {
    let found = match history {
        Some(history) => history
            .assignment_execution(assignment)?
            .map(|execution| (history, execution)),
        None => None,
    };
    let (history, execution) = found
        .ok_or_else(|| CommandError::Rejected(format!("asignación {assignment} inexistente")))?;
    reject_night_model(context, history, &execution, candidate, Some(assignment))
}

fn reject_night_model(
    context: &CommandContext,
    history: &History,
    execution: &str,
    candidate: &NightCandidate<'_>,
    own_assignment: Option<i64>,
) -> Result<(), CommandError> {
    if history.execution_mode(execution)? != Some(ExecutionMode::Night) {
        return Ok(());
    }
    let state = history.model_states_without(own_assignment)?.into();
    let installed = context.installed_families();
    let gate = LaunchGate {
        policy: &context.policy,
        installed: Some(&installed),
    };
    match night_mode_reason(&gate, &state, candidate) {
        Some(reason) => Err(CommandError::Rejected(night_mode_rejection(
            execution, &reason,
        ))),
        None => Ok(()),
    }
}

pub(super) fn reject_night_assignment(
    context: &CommandContext,
    history: &History,
    data: &Row,
) -> Result<(), CommandError> {
    let text = |key: &str| data.get(key).and_then(Value::as_str);
    let (Some(execution), Some(provider), Some(model)) =
        (text("ejecucion_id"), text("proveedor"), text("modelo"))
    else {
        return Ok(());
    };
    let given = |key: &str| data.get(key).unwrap_or(&Value::Null);
    let candidate = match find_model(&context.config, provider, model) {
        Ok(configured) => NightCandidate {
            provider,
            model: &configured.id,
            family: &configured.family,
            version: &configured.version,
        },
        Err(_) => NightCandidate {
            provider,
            model,
            family: given("familia"),
            version: given("version_modelo"),
        },
    };
    reject_night_model(context, history, execution, &candidate, None)
}
