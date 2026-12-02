# Atomic provider toggle

## Context

Web and CLI both update configuration and a user may edit the file in another process.

## Decision

Reuse configuration validation and CAS under the data lock. Use the same revision logic for CLI and HTTP If-Match, then update only habilitado in an atomic replacement. Surface stale versions and block activation of an unverified provider.

## Consequences

New selections see the update. Existing workers and the hosted orchestrator continue. The provider UI explains the scope and displays the observation time.
