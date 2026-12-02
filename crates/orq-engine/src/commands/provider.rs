use super::CommandError;
use super::context::CommandContext;
use crate::store::config::{ToggleOutcome, set_provider_enabled};

pub fn set_enabled(
    context: &CommandContext,
    provider_id: &str,
    enabled: bool,
) -> Result<ToggleOutcome, CommandError> {
    context.release_lock();
    let lock = context.root.lock_exclusive()?;
    Ok(set_provider_enabled(
        &lock,
        &context.files,
        &context.document.revision,
        provider_id,
        enabled,
        &context.registry.validation(),
    )?)
}
