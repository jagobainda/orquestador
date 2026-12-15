# Worker token usage

## Context

[ADR 0039](0039-workers-as-native-subagents.md) returned `usage: null` on every hook-fabricated `turn.step` response for Codex, Antigravity and Kimi workers. Claude Code then reported only a small `subagent_tokens` estimate derived from the answer text size in the Agent map and task notifications, hiding the provider's actual token usage (often hundreds of thousands of cached and uncached input tokens plus output and reasoning tokens).

## Decision

- When `meta.json` contains `metadatos.tokens` with at least one of `entrada`, `salida` or `cache_leida`, the plugin populates `usage` on both `TurnStepStopChunk` and `TurnStepResult` with:
  - `input_tokens`: `entrada` (uncached input tokens, defaulting to `0` if omitted),
  - `cache_read_input_tokens`: `cache_leida ?? 0`,
  - `cache_creation_input_tokens`: `0`,
  - `output_tokens`: `salida` (defaulting to `0` if omitted),
  - `model`: `"<provider>/<modelo>"`.
- Without those token counts, `usage` stays `null`.
- In Claude Code's generated plugin declarations (`claude-plugin/orquestador/.claude-plugin/types/claude-code/index.d.ts`), `TurnCompleteFields.usage` sums real API requests together with what a hook-fabricated response's `stop` chunk states (`TurnStepStopChunk.usage: TurnUsage | null`, where `TurnUsage` extends `ModelUsage` with `model: string`). At the same time, `AgentInfo.usage` and `SessionCost` (`/cost` and `$.session.usage().cost`) explicitly exclude hook-fabricated responses ("nor a response a hook made up"). Declaring `stop.usage` therefore surfaces real worker token counts in turn telemetry without charging `/cost` or Claude quota. Because `AgentInfo.usage` excludes hook-fabricated responses, the Agent map row may keep its own estimate; the final status line, `meta.json` and the assignment's `metricas.tokens` remain the authoritative record.
- Setting `model` to `"<provider>/<modelo>"` identifies the external provider and model in `orq`'s canonical reference format instead of impersonating a Claude API model ID.
- The plugin also appends ` · tokens <total> (entrada <e>, caché <c>, salida <s>, pensamiento <p>)` (omitting absent fields) to the final status line so the orchestrator and transcript always see the complete breakdown, including reasoning tokens (`pensamiento`), which `ModelUsage` has no dedicated field for.

## Consequences

Worker token counts are visible in Claude Code's turn usage and the final status line, while `/cost` and Claude subscription quota remain untouched. Runs without provider token metadata keep `usage: null` and the previous status line unchanged. Whether the Agent map row shows the declared usage, and whether it counts toward a resumed subagent's context window, has not been verified in a live session.
