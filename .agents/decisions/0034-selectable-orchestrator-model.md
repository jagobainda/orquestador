# Selectable orchestrator model

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

The hosted Claude session needs a model selector that reflects which models are enabled. A list hardcoded in the frontend would drift as the effective provider configuration changes.

## Decision

Expose enabled `claude` models in configuration order through the orchestrator catalog endpoint. Use the first model as the default. Each entry's `name` is its ID, because configured models have no display name. Validate the selected ID against that same catalog before reserving a project, then pass it to the hosted CLI with `--model`.

## Consequences

The selector follows the server's effective data-root configuration. With `claude` disabled or no enabled models, the catalog is empty and the start control is disabled. A stale selection rejected by the server creates no run or process.
