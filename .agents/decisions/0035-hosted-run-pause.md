# Hosted run pause

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

The user must be able to pause the hosted orchestrator and resume the same conversation without losing subagent work. Tests with Claude Code 2.1.334 in stream-json showed that `interrupt` cancels every running native `Agent` subagent, even after the turn has ended, and those subagents cannot be resumed. Closing stdin does not pause: the CLI keeps starting turns when a background task finishes and exits afterwards. Ending the process closes the owned job, which kills native subagents and every `orq lanzar` child. `--resume` restores the conversation but the unfinished work is lost. A `PreToolUse` hook registered in `initialize` and answered over stdio denies root tool calls even under `bypassPermissions`, while subagent calls carry `agent_id` and can be told apart.

## Decision

Keep the host process alive while paused. Register one `PreToolUse` hook callback at initialization. While paused, deny every root tool call and any `Agent`, `Task` or `orq lanzar` shell call from any caller; allow everything else. Interrupt the current turn only when no native subagent, no unanswered `Agent` or `Task` call and no foreground `orq lanzar` call is alive; otherwise let the turn end on its own. Withdraw pending interactions on pause. Running workers finish and their results stay in the conversation for the resumed turn. Resume lifts the block and sends one host-authored user message. Worker processes are never suspended: suspending OS processes is unsupported by the CLIs and killing them repeats or loses the step in progress.

## Consequences

A pause is not immediate while native subagents work: the run shows «En pausa» at once, but the orchestrator may still finish its current model step before its next tool call is denied. Every tool call pays one stdio hook round trip. The paused flag lives in memory: a server restart turns a paused run into `interrupted`, like any other active run. Stopping a paused run behaves like stopping a running one. The `orq lanzar` detection matches a shell call whose words contain an `orq` executable, also right after `&&`, `|` or `;`, followed by `lanzar`, so other commands mentioning `lanzar` keep working. It is not a security boundary: subagents keep an arbitrary shell while paused, and a launch hidden behind a nested shell or escapes is not denied. Such a worker still runs inside the host job, so stop and shutdown end it.
