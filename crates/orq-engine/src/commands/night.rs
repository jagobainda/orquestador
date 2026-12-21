use orq_core::config::{Model, find_model};
use orq_core::selection::{
    ExecutionMode, LaunchGate, NightCandidate, night_mode_reason, night_mode_rejection,
};
use orq_core::text::value_text;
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
    let installed = context
        .installed_families()
        .map_err(CommandError::Rejected)?;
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
    let reason = night_mode_reason(&gate, &state, candidate)
        .or_else(|| {
            (assigned.provider != candidate.provider || assigned.model != candidate.model).then(
                || {
                    format!(
                        "la asignación {assignment} es de {}/{} y no de {}/{}",
                        assigned.provider, assigned.model, candidate.provider, candidate.model
                    )
                },
            )
        })
        .or_else(|| {
            (assigned.state != "lanzado")
                .then(|| format!("la asignación {assignment} ya se lanzó o está cerrada"))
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
    let configured = find_model(&context.config, provider, model).ok();
    let candidate = match configured {
        Some(configured) => NightCandidate::configured(provider, configured),
        None => NightCandidate {
            provider,
            model,
            alias: None,
            family: given("familia"),
            version: given("version_modelo"),
        },
    };
    let night = history.execution_mode(execution)? == Some(ExecutionMode::Night);
    let resolved = match configured.filter(|_| night) {
        Some(configured) => Some(resolved_assignment(data, provider, configured)?),
        None => None,
    };
    let data = resolved.as_ref().unwrap_or(data);
    let installed = night
        .then(|| context.installed_families())
        .transpose()
        .map_err(CommandError::Rejected)?;
    Ok(history.record_authorized_assignment(data, |checks| {
        if (checks.mode == Some(ExecutionMode::Night)) != night {
            return Err(format!(
                "el modo de la ejecución {execution} cambió durante el registro; repite"
            ));
        }
        let gate = LaunchGate {
            policy: &context.policy,
            installed: installed.as_ref(),
            authorizations: &checks.authorizations,
            task: text("tarea_id"),
        };
        if night && let Some(reason) = night_mode_reason(&gate, &checks.model_states, &candidate) {
            return Err(night_mode_rejection(execution, &reason));
        }
        let decision = gate.decide(&candidate);
        if relies_on_authorization && let Some(reason) = decision.reason() {
            return Err(reason);
        }
        Ok(decision.authorization_id())
    })?)
}

fn resolved_assignment(
    data: &Row,
    provider: &str,
    configured: &Model,
) -> Result<Row, CommandError> {
    let mut resolved = data.clone();
    for (key, value) in [
        ("version_modelo", &configured.version),
        ("familia", &configured.family),
    ] {
        if let Some(given) = data
            .get(key)
            .filter(|given| !given.is_null() && *given != value)
        {
            return Err(CommandError::Rejected(format!(
                "asignacion.{key}: {} no coincide con la configuración de {provider}/{} ({})",
                value_text(given),
                configured.id,
                value_text(value)
            )));
        }
        resolved.insert(key.to_owned(), value.clone());
    }
    resolved.insert("modelo".to_owned(), configured.id.clone().into());
    Ok(resolved)
}
