use crate::config::Policy;
use crate::text::quoted_list;
use serde_json::Value;

use super::{Attempt, FailedModel, SelectionError, number, required_flag};

pub(super) enum FailureDecision<'a> {
    Stop,
    Continue(&'a str),
    RetrySame {
        action: &'a str,
        failure: &'a FailedModel,
    },
}

impl<'a> FailureDecision<'a> {
    fn for_action(action: &'a str, retry: Option<&'a FailedModel>) -> Self {
        match (action, retry) {
            ("detener", _) => Self::Stop,
            (action, Some(failure)) => Self::RetrySame { action, failure },
            (action, None) => Self::Continue(action),
        }
    }

    pub(super) fn action(&self) -> &'a str {
        match self {
            Self::Stop => "detener",
            Self::Continue(action) | Self::RetrySame { action, .. } => action,
        }
    }
}

pub(super) fn decide_after_failure<'a>(
    policy: &'a Policy,
    failure: &'a FailedModel,
    attempts: &[Attempt],
) -> Result<FailureDecision<'a>, SelectionError> {
    let escalation = &policy.escalation;
    let cause = &failure.cause;
    let rule = escalation.causes.get(cause).ok_or_else(|| {
        let mut known: Vec<_> = escalation.causes.keys().map(String::as_str).collect();
        known.sort_unstable();
        SelectionError::UnknownFailureCause {
            cause: cause.clone(),
            known: quoted_list(known),
        }
    })?;
    let limit = number(escalation.max_task_attempts.as_ref(), "max_intentos_tarea")?;
    if attempts.len() as f64 >= limit {
        return Ok(FailureDecision::Stop);
    }
    let action = || {
        rule.get("accion")
            .ok_or_else(|| SelectionError::MissingKey("accion".into()))?
            .as_str()
            .ok_or(SelectionError::InvalidValue("accion"))
    };
    if cause == "cuota" {
        return Ok(FailureDecision::for_action(action()?, None));
    }
    if !required_flag(rule.get("penaliza"), "penaliza")? {
        return Ok(FailureDecision::for_action(action()?, Some(failure)));
    }
    if cause != "capacidad" {
        let previous = attempts
            .iter()
            .filter(|attempt| {
                failure.reference.split_once('/') == Some((&attempt.provider, &attempt.model))
                    && attempt
                        .failure_cause
                        .as_deref()
                        .and_then(|cause| penalizes(policy, cause))
                        .unwrap_or_default()
            })
            .count();
        if previous as f64
            <= number(
                escalation.max_same_model_retries.as_ref(),
                "max_reintentos_mismo_modelo",
            )?
        {
            return Ok(FailureDecision::for_action(action()?, Some(failure)));
        }
    }
    Ok(FailureDecision::Continue("escalar"))
}

pub(super) fn penalizes(policy: &Policy, cause: &str) -> Option<bool> {
    policy
        .escalation
        .causes
        .get(cause)?
        .get("penaliza")
        .and_then(Value::as_bool)
}
