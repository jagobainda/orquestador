use orq_core::config::{ClaudeTier, find_model, find_provider};
use serde::Serialize;

use super::CommandError;
use super::context::CommandContext;
use crate::providers::{CatalogModel, ProviderIo};

#[derive(Serialize)]
pub struct ModelEquivalent<'a> {
    #[serde(rename = "proveedor")]
    provider: &'a str,
    #[serde(rename = "modelo")]
    model: &'a str,
    #[serde(rename = "equivalente_claude")]
    claude_tier: Option<ClaudeTier>,
}

pub fn equivalent<'a>(
    context: &'a CommandContext,
    provider: &'a str,
    model: &str,
) -> Result<ModelEquivalent<'a>, CommandError> {
    let model = find_model(&context.config, provider, model)?;
    Ok(ModelEquivalent {
        provider,
        model: &model.id,
        claude_tier: model.claude_tier,
    })
}

pub fn catalog(
    context: &CommandContext,
    io: &ProviderIo,
    provider_id: &str,
) -> Result<Vec<CatalogModel>, CommandError> {
    let provider = find_provider(&context.config, provider_id)?;
    for integration in &provider.integrations {
        let adapter = context.registry.find_or_generic(&integration.adaptador);
        if let Some(models) = adapter.catalog(integration, io)? {
            return Ok(models);
        }
    }
    Err(CommandError::Exit(format!(
        "{provider_id}: sin catálogo consultable; verifica IDs con metadatos de sesión"
    )))
}
