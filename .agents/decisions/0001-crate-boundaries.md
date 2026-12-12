# Crate boundaries

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the host in the server no longer exists.

## Context

Phase 6 must verify the domain without SQLite, runtimes or adapter implementations. CLI and server share I/O use cases.

## Decision

Put pure rules in orq-core. Put store, providers and supervisor in orq-engine modules with one edge to core. Keep CLI and server at the edge, with the host in the server and Tauri depending on the server.

## Consequences

This preserves the checkable boundary with a single engine facade. Storage, process management and providers can evolve in independently owned modules. The workspace graph is audited with Cargo metadata and tree.
