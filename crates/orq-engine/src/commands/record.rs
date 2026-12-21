use orq_core::config::{CRITICALITIES, find_model};
use orq_core::selection::{LaunchGate, parse_authorizations};
use serde_json::{Value, json};

use super::CommandError;
use super::context::CommandContext;
use super::night::record_gated_assignment;
use crate::store::history::{History, Row};

pub fn record(context: &CommandContext, kind: &str, data: Row) -> Result<Value, CommandError> {
    let mut history = context.write_history()?;
    let ok = json!({"ok": true});
    Ok(match kind {
        "ejecucion" => json!({"ejecucion_id": record_execution(context, &mut history, &data)?}),
        "fin-ejecucion" => {
            history.finish_execution(&data)?;
            ok
        }
        "tarea" => {
            history.record_task(&data, &context.policy.taxonomy, CRITICALITIES)?;
            ok
        }
        "asignacion" => {
            json!({"asignacion_id": record_assignment(context, &mut history, data, false)?})
        }
        "cierre" => {
            history.record_close(&data, &context.escalation_causes())?;
            ok
        }
        "evaluacion" => json!({
            "evaluacion_id": history.record_evaluation(&data, Some(&context.config))?
        }),
        other => {
            return Err(CommandError::Invalid(format!(
                "tipo de registro desconocido: {other}"
            )));
        }
    })
}

pub fn record_assignment(
    context: &CommandContext,
    history: &mut History,
    mut data: Row,
    relies_on_authorization: bool,
) -> Result<i64, CommandError> {
    complete_model(context, &mut data);
    record_gated_assignment(context, history, &data, relies_on_authorization)
}

fn record_execution(
    context: &CommandContext,
    history: &mut History,
    data: &Row,
) -> Result<Value, CommandError> {
    let granted = data.get("autorizaciones").unwrap_or(&Value::Null);
    let authorizations = if granted.is_null() {
        None
    } else {
        let installed = context
            .installed_families()
            .map_err(CommandError::Rejected)?;
        let gate = LaunchGate {
            policy: &context.policy,
            installed: Some(&installed),
            authorizations: &[],
            task: None,
        };
        parse_authorizations(granted, |family| gate.requires_family(family))
            .map_err(CommandError::Rejected)?
    };
    Ok(history.record_authorized_execution(data, authorizations.as_deref())?)
}

fn complete_model(context: &CommandContext, data: &mut Row) {
    let field = |key: &str| data.get(key).and_then(Value::as_str);
    let Some(model) = field("proveedor")
        .zip(field("modelo"))
        .and_then(|(provider, model)| find_model(&context.config, provider, model).ok())
    else {
        return;
    };
    data.entry("familia")
        .or_insert_with(|| model.family.clone());
    data.entry("version_modelo")
        .or_insert_with(|| model.version.clone());
}
