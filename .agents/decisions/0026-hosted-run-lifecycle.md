# Hosted run lifecycle

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

The hosted Claude session, the store and the WebSocket timeline must agree on run state across exits, stops and server restarts.

## Decision

- The session is confirmed by the first `system/init`. Leader exit 0 ends the run `completed`, a crash `interrupted` and a user stop `canceled`. A stop interrupts the turn only when the state is not `idle`. `session_state_changed` is published only as a host `State`.
- `run.updated` is emitted only from atomic store mutations, and every frame goes through `Timeline::publish`, which appends and broadcasts under the store lock, so sequences stay contiguous per run.
- On server start, all runs left active become `interrupted` and their pending interactions close with `expired`.
- Startup runs `portable::recover` before `install_defaults`, because recovery may delete configuration that did not exist before an interrupted import.

## Consequences

The UI never sees a state that the store does not hold. A restart cannot resume a hosted session; the run keeps its `resumeCommand` for the user.
