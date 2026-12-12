# SQLite legacy schema

Partly superseded by [ADR 0038](0038-providers-only-interface.md): there is no separate app SQLite file.

## Context

The historical store already has v1, v2 and v3 files. Web and CLI can perform independent reads and short writes.

## Decision

Use rusqlite with bundled SQLite and rusqlite_migration for the three user_version steps. Use WAL, 30 s busy timeout, foreign keys and short immediate write transactions. Normal v3 queries skip migration. Keep app activity in a separate SQLite file and run blocking work off the server runtime.

## Consequences

Existing v3 files interoperate and older files can migrate on a staged copy or in the app root. An unsupported version fails with a bounded message. App events evolve independently.
