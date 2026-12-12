# Hosted run coordination

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

The F6b and F6c reviews found races and gaps around a hosted run: an import commit could overlap a run start, a canceled start request could leave an unsupervised run, the terminal state could reach the browser before the viewer's last frames, an answer could be consumed and then lost, external workers launched by a subagent always hung from `root`, and a permission card showed only the first 4 KiB of what the user approved.

## Decision

- The start reservation and the import commit both hold the server's import mutex, so they exclude each other. A server-owned task reserves the project, starts the host and supervises the run. The HTTP handler only waits for the created run. Shutdown joins every such task. See [ADR 0032](0032-one-active-run-per-project.md).
- The session publishes the terminal `run.updated` last. It first hands the terminal host state to the viewer, which drains its observations and makes one final tick over plan, launch records and logs before its thread ends.
- An answer reserves the control and observation queue slots first. It then consumes the pending request and enqueues the reply while holding the broker lock, so `stop` cannot close stdin between the two and a concurrent close or withdrawal leaves the answer stale.
- The host emits a `LaunchLink` for every `--meta <path>` of a shell tool call whose words include `lanzar`, attributed to the agent that made the call. The viewer parents a launch record to that agent when its `metaPath` matches exactly one agent's links, and to `root` otherwise. It resolves the parent once, when it first sees the record, for both the worker and its events.
- When the CLI requests permission, the card shows the whole tool input as compact JSON, without redaction or truncation, up to 256 KiB. A larger input is denied without a card.
- The hosted root conversation comes only from stdout. The host no longer passes `--include-partial-messages`, because nothing rendered partial deltas.

## Consequences

A start waits for a running import commit. After the session ends, an answer reports the run inactive. A launch whose call quotes `--meta` with an unsupported shell syntax, or whose path is reused by several agents, falls back to `root`. A secret-shaped value in a permission input stays visible on the live card, because the user must see exactly what they approve. Stored frames still carry only the interaction reference. Root assistant text appears per complete message.
