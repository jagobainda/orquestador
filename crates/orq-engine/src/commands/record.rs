use orq_core::config::{CRITICALITIES, find_model};
use serde_json::{Value, json};

use super::CommandError;
use super::context::CommandContext;
use super::night::reject_night_assignment;
use crate::store::history::Row;

pub fn record(context: &CommandContext, kind: &str, mut data: Row) -> Result<Value, CommandError> {
    let mut history = context.write_history()?;
    let ok = json!({"ok": true});
    Ok(match kind {
        "ejecucion" => json!({"ejecucion_id": history.record_execution(&data)?}),
        "fin-ejecucion" => {
            history.finish_execution(&data)?;
            ok
        }
        "tarea" => {
            history.record_task(&data, &context.policy.taxonomy, CRITICALITIES)?;
            ok
        }
        "asignacion" => {
            complete_model(context, &mut data);
            reject_night_assignment(context, &history, &data)?;
            json!({"asignacion_id": history.record_assignment(&data)?})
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
