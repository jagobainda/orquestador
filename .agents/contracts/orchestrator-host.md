# Orchestrator host contract

The host connects an application run to a long-lived CLI conversation. It lives inside `orq-server::host` and uses the engine's process ownership rules. The server owns the lifecycle and the viewer. Host implementation details stop at this trait. Rust pseudocode:

```rust
pub trait OrchestratorHost: Send + Sync {
    fn start(&self, request: HostStart) -> HostFuture<HostedSession>;
    fn resume_command(&self, session: &SessionRef) -> Option<String>;
}

pub struct HostedSession {
    pub id: SessionRef,
    pub handle: Box<dyn HostSession>,
    pub observations: HostObservationReceiver,
}

pub trait HostSession: Send + Sync {
    fn send_user_message(&self, message: UserMessage) -> HostFuture<MessageReceipt>;
    fn answer(&self, interaction: InteractionId, answer: InteractionAnswer) -> HostFuture<()>;
    fn stop(&self) -> HostFuture<()>;
    fn pause(&self) -> HostFuture<()>;
    fn resume(&self) -> HostFuture<()>;
}
```

`HostFuture<T>` is an owned boxed Send future returning `Result<T, HostError>`. `HostStart` provides the app run UUID, canonical working directory, private run directory, launch context, initial prompt and validated `model: String`. `SessionRef` holds the host kind and confirmed external session ID. `HostObservation` describes normalized messages, tool observations, native task relationships, state, pending interactions, interaction close and terminal exit. Use a single bounded writer queue per session and prioritize protocol responses and stop. A saturated queue returns a stable, safe error. A server can host several sessions at once, one active run per project. Each run has its own host, viewer, run directory and [handoff context](data.md#hosted-run-handoff). Keep session state independent of browser connections.

## Hosted Claude in v1

Resolve the actual CLI through the engine. Use the verified version and discover capabilities with the SDK-style initialization handshake. Spawn in the canonical project with `-p --input-format stream-json --output-format stream-json --verbose --replay-user-messages --forward-subagent-text --session-id <uuid> --permission-mode bypassPermissions --permission-prompt-tool stdio --model <id>`. Pass `--model` and the validated ID as separate argument vector elements. Use direct process spawning without a shell or `--dangerously-*` flags. Require Claude Code 2.1.334 or newer. The child environment is the server's environment with these changes:

- Remove every inherited variable whose name starts with `CLAUDE`, except the exact allowlist `["CLAUDE_CONFIG_DIR"]`.
- Set `CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1`.
- Set `ORQ_DATA_DIR`, `ORQ_APP_RUN_ID` and `ORQ_APP_RUN_DIR` as defined by the [hosted run handoff](data.md#hosted-run-handoff).

Advertised capabilities and version control optional behavior. The project is trusted only after user selection and launch. The UI explains that the chosen project can supply Claude hooks and MCP tooling.

Native subagents inherit the permission mode. `AskUserQuestion` still arrives through `can_use_tool` over stdio. Claude's `permissions.disableBypassPermissionsMode` policy can silently fall back to `default`. If the root session's `system/init` (its own `session_id`, no `parent_tool_use_id`) reports a `permissionMode` other than `bypassPermissions`, publish the following message once in the root conversation. An `init` without `permissionMode` does not count. Continue serving any permission cards the CLI requests through the [interaction broker](questions-permissions.md).

```json
{"kind":"message","content":{"speaker":"system","provisional":false,"text":"El modo sin confirmaciones está deshabilitado por una política de Claude Code; esta sesión pedirá permisos."}}
```

Check `orquestador` in the initialization command/skill list before dispatch. Send the first user message as `/orquestador <prompt>` unless the pasted text already starts with that command. Keep stdin open across turns. Follow-ups are serialized and correlated by client UUID to replays. User text travels in NDJSON on stdin.

```json
{"type":"user","uuid":"22222222-2222-4222-8222-222222222222","message":{"role":"user","content":"/orquestador Revisa el plan."},"parent_tool_use_id":null,"session_id":"11111111-1111-4111-8111-111111111111"}
```

Project task/tool metadata and CLI transcript sources produce observations for the [normalized event contract](normalized-event.md). Read stdout as NDJSON with the 16 MiB line limit of [ADR 0010](../decisions/0010-jsonl-tail-and-correlation.md). H1 observed a 51,086-byte `initialize` response. Parse whole lines, ignore additive unknown event types and handle recurring init without resetting the conversation. Accept both Agent and Task names for native task creation. `result` closes a turn. H1 fixed these rules:

- `session_state_changed` drives the run state: `running → running`, `requires_action → awaiting_input`, `idle → idle`. Only `idle` means the orchestrator waits for the user. A `result` without a following `idle`, as with background subagents, keeps the run `running`.
- A `control_response` resolves a pending host request only when its `request_id` is one the host generated, such as `initialize` or `interrupt`. The CLI echoes every response the host sends to a CLI-originated request with the same `request_id`. Discard those echoes. They never open, close or fail an interaction.
- Never send `account`, `stored_login_organization_uuid`, `messaging_socket_path` or `task_notification.output_file` to the UI, logs or persistence. Drop them when parsing.
- The user bubble shows exactly the text the user submitted, not the `/orquestador` prefix the host adds. The replayed user record with the host's UUID confirms delivery and is not rendered again. User-role records without one of the host's UUIDs, `tool_result` content or `parent_tool_use_id` come from command or skill expansion. They are not rendered. The first expansion adds one system message `Skill orquestador cargada.` with no skill content.

Stdio EOF, process exit and explicit stop are separate signals. When stopping, close outstanding interactions, request interrupt if supported, wait for a result within five seconds, close stdin, then give the child up to five seconds to exit before ending the owned job. Drain and publish final state in a bounded shutdown. A crash closes the job and leaves the run interrupted.

## Pause

The `initialize` request registers `{"PreToolUse":[{"matcher":null,"hookCallbackIds":["orq_pause"]}]}` in `hooks`. The host answers every `hook_callback` for `orq_pause` over stdio and never fails a turn on an unknown callback ID. When not paused it allows the call with an empty hook output. While paused it denies, with `permissionDecision:"deny"` and the reason «Orquestador en pausa: no ejecutes herramientas ni lances trabajadores hasta que el usuario lo reanude.»:

- every call without `agent_id` in the hook input, which comes from the root;
- every `Agent` or `Task` call;
- every shell call whose command launches `orq lanzar`, using the same detection as launch links.

Other subagent calls are allowed, so native and CLI workers finish. The host tracks live native subagents from task start and notification events and `system/background_tasks_changed`, and every `Agent` or `Task` call and foreground shell call that runs `orq lanzar` from its `tool_use` until its `tool_result`. Only a root `idle` state clears foreground tracking; a `result` alone does not. The interrupt decision is taken under the state lock right before the request is queued. `pause` sets the paused flag, withdraws outstanding interactions (closing them as `withdrawn` and answering the CLI with `deny` and the pause reason, so a live subagent is never left blocked) and sends `interrupt` only when the CLI is busy and none of those is alive. It never interrupts a turn while any is alive, because `interrupt` cancels native subagents for good. Turns the CLI starts by itself while paused, such as task notifications, run with root tools denied. `resume` clears the flag and sends one user message, «Reanudado por el usuario: continúa donde lo dejaste.», with a host UUID. That message is not rendered as a user bubble. The root conversation shows the system messages `Orquestador en pausa.` and `Orquestador reanudado.` instead. `stop` while paused follows the stop sequence above. See [ADR 0035](../decisions/0035-hosted-run-pause.md).

## Recovery

Record the assigned session UUID at startup and mark it confirmed on authenticated initialization output from that child. On restart identify previously active runs as interrupted, close their pending interactions and offer `claude --resume <uuid>` in the original project for the confirmed session. V1 offers manual recovery and a read-only timeline. Any future hosted resume must reuse permission mode and the selected transport with `--resume` in place of `--session-id`, and require a new user action. There is no worker recovery or control surface.
