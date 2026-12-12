# Launch progress from owned logs

## Context

The [Claude Code plugin](../contracts/claude-code-plugin.md) shows a worker's progress live in its subagent row. `orq lanzar --progreso` must print that progress without changing the meta on stdout, without delaying cancellation or the timeout, and without printing an event twice.

## Decision

- A scoped thread follows the transcript while the supervisor keeps its 25 ms wait loop for exit, timeout and the cancellation marker. The thread resolves the transcript sources itself and polls them every 400 ms.
- It follows only `OwnedLog` sources, the worker's own logs. Codex rollouts, the Kimi wire, the Claude session JSONL and the Antigravity database describe the same events with no key shared between sources ([ADR 0025](0025-transcript-attribution-and-dedup.md)), so reading them would print events twice. Each event is still printed once by its `dedup_key`.
- It prints final assistant messages and tool calls only. Provisional text, tool results, status and user or system messages are skipped.
- When the worker exits, the thread drains what is left before the final meta is written, so every progress line precedes the meta.

## Consequences

The line format is in the [CLI contract](../contracts/orq-cli.md#launch-progress). Progress lags the worker by up to about 400 ms. A provider that writes nothing useful to its own logs shows no progress, and its launch is otherwise unchanged.
