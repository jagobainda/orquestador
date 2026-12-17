# Static provider registry

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the viewer no longer exists. The generic adapter remains the fallback for unknown historical integration IDs.

## Context

Configuration, execution and presentation need to recognize new integrations from one source.

## Decision

Use one object-safe provider trait, one compile-time registry list with one module declaration and one registry entry per module, and a generic viewer fallback. Modules are declared outside any macro so `cargo fmt` reaches them. Core receives plain descriptors. Run the same suite for every adapter and an injected fictional provider.

## Consequences

Adding modules reuses the existing wire and config envelopes. Unknown historical IDs remain visible. Unknown configured launch integrations fail strict validation. The supervisor resolves npm shims only from the entries the registered adapters declare.
