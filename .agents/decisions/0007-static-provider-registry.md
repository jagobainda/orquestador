# Static provider registry

## Context

Configuration, execution and presentation need to recognize new integrations from one source.

## Decision

Use one object-safe provider trait, one compile-time registry list with one declarative registration line per module, and a generic viewer fallback. Core receives plain descriptors. Run the same suite for every adapter and an injected fictional provider.

## Consequences

Adding modules reuses the existing wire and config envelopes. Unknown historical IDs remain visible. Unknown configured launch integrations fail strict validation.
