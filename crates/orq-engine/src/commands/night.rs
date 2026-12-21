use orq_core::config::find_model;
use orq_core::selection::{
    ExecutionMode, LaunchGate, ModelState, NightCandidate, night_mode_reason, night_mode_rejection,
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
            .assigned_model(assignment)?
            .map(|assigned| (history, assigned)),
        None => None,
    };
    let (history, assigned) = found
        .ok_or_else(|| CommandError::Rejected(format!("asignación {assignment} inexistente")))?;
    if history.execution_mode(&assigned.execution)? != Some(ExecutionMode::Night) {
        return Ok(());
    }
    let state = history.model_states_without(Some(assignment))?.into();
    let installed = context.installed_families();
    let held: Vec<_> = history
        .assignment_authorization(assignment)?
        .into_iter()
        .collect();
    let gate = LaunchGate {
        policy: &context.policy,
        installed: Some(&installed),
        authorizations: &held,
        task: None,
    };
    let reason = night_mode_reason(&gate, &state, candidate).or_else(|| {
        (assigned.provider != candidate.provider || assigned.model != candidate.model).then(|| {
            format!(
                "la asignación {assignment} es de {}/{} y no de {}/{}",
                assigned.provider, assigned.model, candidate.provider, candidate.model
            )
        })
    });
    match reason {
        Some(reason) => Err(CommandError::Rejected(night_mode_rejection(
            &assigned.execution,
            &reason,
        ))),
        None => Ok(()),
    }
}

pub(super) fn reserve_night_launch(
    context: &CommandContext,
    assignment: i64,
) -> Result<(), CommandError> {
    if context.read_history()?.is_none() {
        return Ok(());
    }
    let pid = i64::from(std::process::id());
    Ok(context
        .write_history()?
        .reserve_night_launch(assignment, pid)?)
}

pub(super) fn record_gated_assignment(
    context: &CommandContext,
    history: &mut History,
    data: &Row,
    relies_on_authorization: bool,
) -> Result<i64, CommandError> {
    let text = |key: &str| data.get(key).and_then(Value::as_str);
    let (Some(execution), Some(provider), Some(model)) =
        (text("ejecucion_id"), text("proveedor"), text("modelo"))
    else {
        return Ok(history.record_assignment(data)?);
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
    let night = history.execution_mode(execution)? == Some(ExecutionMode::Night);
    let installed = night.then(|| context.installed_families());
    let state: ModelState = if night {
        history.model_states()?.into()
    } else {
        ModelState::default()
    };
    Ok(
        history.record_authorized_assignment(data, |authorizations| {
            let gate = LaunchGate {
                policy: &context.policy,
                installed: installed.as_ref(),
                authorizations,
                task: text("tarea_id"),
            };
            if night && let Some(reason) = night_mode_reason(&gate, &state, &candidate) {
                return Err(night_mode_rejection(execution, &reason));
            }
            let decision = gate.decide(candidate.provider, candidate.model, candidate.family);
            if relies_on_authorization && let Some(reason) = decision.reason() {
                return Err(reason);
            }
            Ok(decision.authorization_id())
        })?,
    )
}
