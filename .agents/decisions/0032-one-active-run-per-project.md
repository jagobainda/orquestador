# One active run per project

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

Users need to orchestrate several local projects from one desktop or web instance. Each project needs one owner for its active run. We ruled out sharing a data root among several server processes because it would require coordinating SQLite state, interrupted-run recovery and portable import across processes.

## Decision

Keep the lifetime server lock per data root and maintain a registry of active runs by canonical project ID in that server. Reserve the project under the import mutex before starting the host. The server rejects a duplicate project start and blocks import commits while the registry contains any active run. Give each run its own host, viewer and handoff directory. See the HTTP contract.

## Consequences

Several projects can run independently in one instance. Run IDs continue to scope interactions and sequences. The desktop treats activity in any project as active. Shutdown stops all active hosts and joins their drivers. Startup recovery remains the responsibility of the sole server for the data root.
