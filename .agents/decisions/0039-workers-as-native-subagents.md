# Workers as native subagents

Partly superseded by [ADR 0047](0047-worker-token-usage.md): a worker answer now declares the provider's token usage instead of `usage: null`.

## Context

The orchestrator launched Codex, Antigravity and Kimi workers with `orq lanzar` from a shell tool call. Claude Code showed them only as a running command: no Agent map row, no live progress, and the orchestrator spent tokens waiting for them. Claude Code plugins can define agent types and answer a subagent's `turn.step` from a hooks module without a model request.

## Decision

- The `orquestador` plugin in `claude-plugin/orquestador/`, published through the local marketplace `claude-plugin/`, defines one agent type per provider, `orquestador:<provider>`, as the [plugin contract](../contracts/claude-code-plugin.md) specifies.
- Its `turn.step` hook for these agents never calls `next`, so the turn makes no model request and reports `usage: null`. The worker spends zero Claude tokens.
- The orchestrator passes the launch as a one-line JSON header followed by the track block. The provider comes from the agent type. The skill keeps the `[<task ID>] ` prefix of the Agent `description`.
- The hook spawns `orq lanzar ... --progreso` without a shell and shows each progress line as a `thinking` chunk, which Claude Code displays and does not pass to the orchestrator ([ADR 0040](0040-launch-progress-from-owned-logs.md)). The final text is the worker report and one status line.
- An aborted dispatch runs `orq cancelar --meta` and ends the `orq` process, whose Job Object kills the worker tree.
- The Agent map row label shows provider, model and effort from `$.state`.

Claude Code's task notification still reports `subagent_tokens` as an estimate of the answer text size. The generated Claude Code declarations define `AgentInfo.usage` and `/cost` from model requests and exclude responses fabricated by hooks. The worker's answer enters the orchestrator's context as the Agent result without spending the worker's Claude quota.

## Hook budget

A `turn.step` that never calls `next` ran a 16-minute worker without hitting a hook budget. A test mod, `orq-exp:espera`, waited in its `turn.step` for a `$.process.spawn` child, `powershell` running `Start-Sleep`. In Claude Code 2.1.341 in VS Code it finished normally after 960 s (960.6 s, exit code 0), and a second run of 60 s did too. Both reported `input_tokens: 0` and `output_tokens: 0` in the subagent message. The user confirmed that the row appears in the VS Code Agent map and that progress emitted as `thinking` shows when the row is opened.

## Alternatives

- A plugin tool registered with `$.tool.register` and run through `tool.run`, called by a fabricated `tool` chunk from `turn.step`, also costs zero tokens and has no documented time limit. It needs a registration, a second step, hiding the tool from the main thread and permission handling, so it was not chosen. The hook budget experiment showed it is not needed.
- A separate panel, in the app or as a plugin pane, would duplicate the Agent map, stay invisible in the VS Code and desktop agent views and keep the removed viewer stack ([ADR 0038](0038-providers-only-interface.md)).

## Consequences

Workers appear in the Agent map of the terminal, VS Code and the desktop app wherever the plugin is installed and `orq` runs locally. `$.process` is available only to locally run CLI sessions, so cloud sessions cannot launch workers. Resuming a worker subagent with SendMessage launches again only when the new message is a valid header. `orq` must be on `PATH` or configured through `orqPath`.

## Accepted risks

- The orchestrator supplies the header paths `repo`, `meta`, `salida`, `briefs` and `add_dir`. It can already run `orq lanzar` with its shell tool, so the plugin adds no privileges and imposes no path roots.
- A cancellation arriving before the worker starts can be lost when a meta path is reused. The skill uses a separate meta path for each attempt.
