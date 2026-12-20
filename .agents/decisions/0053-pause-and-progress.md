# Pause cuts and progress estimation

## Context

Long orchestrated runs need a clean way to pause and resume from chat without losing work, consuming retry budgets or distorting model quality metrics, and users want an objective progress percentage and remaining-time range on every status update instead of a model guessing by eye. Other sessions may keep running an older `orq` binary against the same SQLite history, so the schema cannot advance for this change.

## Decision

- **Pause cut without schema changes:** A worker stopped by a pause is marked by `estado = 'cancelado'` and `metricas.aviso == "pausa"` (exact string), written through the existing `registrar cierre` command by `asignacion_id` while preserving omitted `duracion_s`, `fin`, `codigo_salida` and `tokens`. One shared predicate in `orq-core` excludes pause cuts from `max_intentos_tarea`, same-model retry counts, evidence samples, attempt penalties and `fallos_operativos`. All other `cancelado` assignments and non-string `aviso` values behave as before.
- **Duration cap on close by task:** When `registrar cierre` closes by `tarea_id` and `proveedor` (the path the Claude Code plugin uses for native Claude subagents), a numeric `duracion_s` is capped to the elapsed seconds between the assignment's `inicio` and now (minimum 0, rounded to 1 decimal), reducing only and never increasing. Combined with recording a fresh assignment when resuming a native subagent, pause downtime stays out of recorded durations. Closing by `asignacion_id` is unchanged.
- **Read-only `orq progreso`:** `orq progreso --plan <JSON> --ejecucion <ID>` estimates progress and remaining time in `orq-core` from `plan.json` (which gains an optional trailing `complejidad` 1–5 field ignored when absent or invalid) and a temporary snapshot copy of the history, matching `orq metricas` ([ADR 0041](0041-flow-metrics-and-release-cutoff.md)).
- **Weights, closing reserve and remaining-time factors:** Task weights use the median `duracion_s` of completed assignments for the same canonical role and complexity when at least 5 samples exist, falling back to the role median and then per-role constants (`exploracion`/`revision` 400 s, `implementacion` 700 s, `integracion` 800 s). In-progress and paused tasks receive credit capped at 90% of their weight. A `CLOSING_SHARE` of 10% reserves weight for orchestrator wrap-up, keeping open runs at most 95% and reserving 100% for closed executions with all counted tasks finished. Remaining minutes multiply pending weight by 0.7 (floored to 5 min) and 1.2 (ceiled to 5 min), derived from the observed quartiles of wall-clock duration over summed assignment durations across 49 runs (0.68 and 1.17, median 0.90).
- **Rejected alternatives:**
  - *Claude Code plugin hook for pause:* works only in Claude Code and changes a plugin loaded directly by live sessions.
  - *OS process suspension:* vendor CLIs do not survive arbitrary suspend/resume across streams and timeouts, and cannot survive a machine shutdown.
  - *Model-estimated percentage:* drifts arbitrarily and is biased optimistic.
  - *New assignment state in SQLite:* requires bumping `SCHEMA_VERSION`, which breaks older `orq` binaries reading the same history.

## Consequences

Older `orq` builds continue to open the v4 history without migration. Pause cuts no longer exhaust retry limits or penalize models, and resumed native subagents record work time rather than wall time across the pause. Progress estimates cost one read-only snapshot copy of the history per invocation and stay bounded and deterministic even on extreme or incomplete plans.
