# Launch outcome and quota warning

## Context

A worker can write its full report and then hit a provider quota limit before its CLI exits. The adapter then classifies the run as `fallido` with cause `cuota`, although the work was delivered. Selection evidence discards every assignment whose failure cause does not penalize as an operational failure, so the evaluation of a delivered report never counts. Codex also received `-o <salida>` and overwrote a report the worker had written with its last message. The quota reset that providers report had nowhere to go in the history.

## Decision

- When the classification is `fallido` with `cuota` and the worker delivered, as the [launch meta](../contracts/orq-cli.md#launch-meta) defines it, `lanzar` records `terminado` with `aviso: "cuota"` and no `causa_fallo`. A quota failure without delivery stays `fallido` with `causa_fallo: "cuota"`.
- No adapter passes `salida` to a vendor CLI. Codex's final report comes from the last completed `agent_message` on its stdout, and `orq` writes `salida` only when it does not exist, as for Antigravity and Kimi.
- `aviso` and `reset_cuota` are merged into the assignment's `metricas` by the automatic close, not stored in new columns, so the history schema stays at version 3.
- The quota patterns live once in the provider layer and every adapter that classifies quota uses them over its own error source.
- With no final response or explicit error, Antigravity derives a permission diagnostic from the denied actions and any matching tool targets, falling back to a stderr permission denial from `jetski:` when the action list is absent or names no action. This diagnostic keeps the permission classification even when a target contains a quota marker.
- A launch that fails before the worker starts, or is rejected, closes a still `lanzado` assignment as `fallido`/`infraestructura`. The original error is what `orq` reports; a failure of that close is not reported over it.

## Consequences

The plugin and the orchestrator see a delivered report as completed and learn about the lost quota from `aviso`, `detalle_error` and `reset_cuota`. An explicit `registrar cierre` with `metricas` replaces the merged keys. Kimi's quota pattern is not verified against a live run, and a Codex reset given as a local time is not parsed.
