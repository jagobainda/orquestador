use serde_json::{Value, json};

use super::context::CommandContext;

pub fn summary(context: &CommandContext) -> Value {
    let providers: Vec<Value> = context
        .config
        .providers
        .iter()
        .map(|provider| {
            let models: Vec<String> = provider
                .models
                .iter()
                .map(|model| {
                    if model.enabled {
                        model.id.clone()
                    } else {
                        format!("{} (deshabilitado)", model.id)
                    }
                })
                .collect();
            json!({
                "proveedor": provider.id,
                "habilitado": provider.enabled,
                "verificacion": provider.verification_state,
                "modelos": models,
            })
        })
        .collect();
    let categories: Vec<&String> = context.policy.taxonomy.keys().collect();
    json!({"ok": true, "proveedores": providers, "categorias": categories})
}
