# Normalized event contract

Each provider adapter turns the records of its worker's transcript sources into this provider-neutral JSON tagged union through `transcript_sources` and `normalize` ([adapter contract](provider-adapter.md)). `orq lanzar --progreso` consumes it from the worker's owned logs while the worker runs and prints one stderr line per final assistant message and tool call, in the format of the [CLI contract](orq-cli.md#launch-progress). All fields in the envelope are required. Nullable fields represent unavailable data. The consumer supplies the envelope identity (`runId`, `agentId`, `parentAgentId`, `role`, `provider`, `model`, `effort`) through `TranscriptContext`; the adapter supplies event IDs, timestamps and content, and links native child agents to their callers. Agent IDs and event IDs are opaque and scoped to one launch. Unknown worker roles remain null.

```text
Event = {
  id: string, runId: uuid, agentId: string, parentAgentId: string | null,
  role: orchestrator | exploration | implementation | integration | review | null,
  provider: string, model: string | null, effort: string | null,
  timestamp: RFC3339, receivedAt: RFC3339, timestampSource: provider | received,
  kind: message | tool_use | tool_result | console_ended | result | status,
  content: Message | ToolUse | ToolResult | ConsoleEnded | Result | Status
}
Message = { speaker: user | assistant | system, text: string, provisional: boolean }
ToolUse = { callId: string, name: string, inputSummary: string, console: Console | null }
Console = { command: string, description: string | null, background: boolean }
ToolResult = { callId: string, output: string, isError: boolean }
ConsoleEnded = { callId: string, outcome: succeeded | failed | canceled | unknown, exitCode: integer | null, durationMs: integer | null }
Result = { scope: turn | worker, outcome: succeeded | failed | timed_out | canceled, summary: string | null, exitCode: integer | null }
Status = { state: starting | running | idle | awaiting_input | completed | failed | timed_out | canceled | interrupted | unknown, detail: string | null }
```

Thread role means assignment role. Message speaker identifies who wrote a message. Provider status uses effective model/effort when verified, requested values otherwise. Use provider timestamp when present, receipt time otherwise. Tool arguments, results and fallback text are redacted and bounded after parsing: `inputSummary` to 4 KiB, `output` and `text` to 64 KiB, cut at a character boundary. These projection limits are separate from the 16 MiB NDJSON line read limit in [ADR 0010](../decisions/0010-jsonl-tail-and-correlation.md). Keep control requests out of transcript payloads and omit provider reasoning and raw diagnostics. A provisional text update reuses its event ID and supersedes the earlier content. A later canonical message replaces the provisional through that same ID.

Example full event:

```json
{"id":"message:1","runId":"11111111-1111-4111-8111-111111111111","agentId":"worker","parentAgentId":null,"role":"implementation","provider":"codex","model":"model-1","effort":"high","timestamp":"2026-12-02T18:00:00Z","receivedAt":"2026-12-02T18:00:00Z","timestampSource":"provider","kind":"message","content":{"speaker":"assistant","text":"Inicio el trabajo.","provisional":false}}
```

| Source example | Normalized fields and join |
| --- | --- |
| Native Claude subagent `Read` block | `tool_use {callId:"tool_read",name:"Read",inputSummary:"README.md",console:null}`. Link sidecar `toolUseId` to Agent call, or stream `parent_tool_use_id`. Join the tool result by call ID. Use `run_id` for repeated native task activity when provided. |
| Claude CLI worker `system/init` then `result` | `status {state:"running",detail:null}`, then `result {scope:"turn",outcome:"succeeded",summary:"Listo",exitCode:null}`. Join worker-owned session from `session_id`. |
| Codex rollout `response_item.function_call_output` | `tool_result {callId:"call_1",output:"Hecho",isError:false}`. Join rollout `session_meta.payload.id` to stdout thread ID. Prefer stdout and collapse alternative projections by verified native IDs. |
| Kimi stdout `role:"assistant"`, then wire `tool.result` | `message {speaker:"assistant",text:"Reviso los datos.",provisional:false}` then a correlated tool result when available. Locate wire after `session.resume_hint.session_id`. |
| Antigravity `step_update` with `step_index` | `message {speaker:"assistant",text:"Procesado",provisional:true}` keyed by conversation and step. Finalize on the terminal step update. The database supplies only verified metadata in v1. |
| Unregistered worker stdout | `message {speaker:"system",text:"Salida del trabajador",provisional:false}`. |

Transcripts use polling with offsets and validated source identities. When a stable event ID is missing, use source identity and byte offset for that source. Never merge across sources on text similarity. Serve canonical provider IDs first, use a secondary source to fill gaps or enrich metadata, and keep the live source as the sole content projection when the secondary lacks stable cross-source keys. A process exit is the terminal worker authority. A provider result closes a turn. Native task notifications or sidecars close native tasks. Unknown source records are ignored with bounded diagnostics. See [ADR 0010](../decisions/0010-jsonl-tail-and-correlation.md).

## Console actions

`ToolUse.console` defaults to null, including events with the field omitted or null. Claude `Bash` and, when available, `PowerShell` tool calls use `input.command` redacted and bounded to 4 KiB, `input.description` when present, and `background` set when `input.run_in_background == true`. This applies to native subagents and CLI workers. Codex `command_execution` provides `command`, `description:null` and `background:false`. Other providers leave `console` null.

Emit `console_ended` only for Claude background commands. For `system/task_started` with `task_type:"local_bash"`, link the task to the original `tool_use` by matching `tool_use_id` to `callId`. Use terminal `system/task_updated` (`completed`, `failed`, `killed`) or `system/task_notification` for the correlated `local_bash` task. Map `completed` to `succeeded`, `failed` to `failed`, and `killed` or `stopped` to `canceled`. Records with another or missing status emit nothing. Reuse the original `agentId` and emit once per `callId` even if both terminal records arrive. Claude sends the terminal `task_updated` first and the `task_notification` with the real `duration_ms` and `exit_code` next, so the adapter holds the ending built from `task_updated` until the following record. When that record is the notification, it completes the held ending with those values; any other record releases it unchanged. The adapter keeps open background calls and `local_bash` tasks apart from subagent correlation and forgets them once the task notification arrives, so shell tasks never become native task agents.

## Provider source locations

- Claude transcript is `<CLAUDE_CONFIG_DIR or ~/.claude>/projects/<cwd-slug>/<session-id>.jsonl`. Derive the slug from the canonical launch cwd as in E2c §1, verify by session ID, and use bounded verified UUID lookup when the slug misses. Native tasks add `<session-id>/subagents/agent-<id>.jsonl` and the matching `.meta.json` beneath that project directory. The worker CLI uses its own distinct session ID.
- Codex uses `<CODEX_HOME or ~/.codex>/sessions/YYYY/MM/DD/rollout-*.jsonl`. Search the launch date and neighboring dates only, and verify exact thread ID in `session_meta.payload.id`. Compressed or paged formats fall back to owned stdout in v1.
- Kimi uses `<KIMI_CODE_HOME or ~/.kimi-code>/sessions/<workspace>/<session-id>/agents/main/wire.jsonl`. Verify the ID and project against the hint and session state. Owned stdout supplies live text before the hint.
- Antigravity uses a read-only `~/.gemini/antigravity-cli/conversations/<conversation-id>.db` lookup by verified `trajectory_meta.cascade_id`. Open it only with the URI `file:<path>?mode=ro&immutable=1`, or on a temporary copy, as the [foreign SQLite rule](../general.md) requires. A read failure leaves the metadata unknown. Use stdout for the live transcript and leave opaque BLOB fields uninterpreted.

The provider module resolves and validates each vendor location. Only sources owned by the launch or verified for its session can publish content. Ignore ambiguous hits, path traversal and arbitrary paths suggested by transcripts.
