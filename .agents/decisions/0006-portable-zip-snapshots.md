# Portable ZIP snapshots

## Context

Export must include committed WAL history and avoid machine-local records or credentials.

## Decision

Use VACUUM INTO to obtain a consistent standalone database under the portable data lock. Put it with the two configuration files and manifest in a strict four-entry ZIP. Validate and stage import, require confirmation and save a rollback backup before replacement.

## Consequences

No sidecars or local app sessions travel with the ZIP. Fixed entries and size limits bound extraction. Replacement needs a recovery record for interruption between file swaps.
