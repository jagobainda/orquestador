# Atomic provider toggle

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the hosted orchestrator and the toggle scope notice no longer exist.

## Context

Web and CLI both update configuration and a user may edit the file in another process.

## Decision

Reuse configuration validation and CAS under the data lock. Use the same revision logic for CLI and HTTP If-Match, then update only habilitado in an atomic replacement. Surface stale versions and block activation of an unverified provider.

## Consequences

New selections see the update. `orq proveedor` exits 1 on a stale revision and 2 for an unknown or unverified provider, leaving the file intact. Existing workers and the hosted orchestrator continue. The provider UI explains the scope and displays the observation time.
