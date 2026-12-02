use orq_core::config::find_provider;

use super::CommandError;
use super::context::CommandContext;
use crate::providers::{CatalogModel, ProviderIo};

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
