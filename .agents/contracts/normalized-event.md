# Normalized event contract

The viewer emits a provider-neutral JSON tagged union. All fields in the envelope are required. Nullable fields represent unavailable data. A run UUID identifies the application run. Agent IDs and event IDs are opaque and run-scoped. `agentId` is `root`, `task:<task_id>` or `launch:<launchId>` and equals the `Worker.id` of the [hosted run handoff](data.md#hosted-run-handoff). The viewer scopes the adapter event IDs of a launched worker as `launch:<launchId>/<id>` so fallback IDs such as `stdout:<offset>` never collide between workers; root and native task event IDs are unchanged. The root agent's parent is null. The host resolves native or external children to an existing agent before publication. A launched worker's parent is the agent whose observed `orq lanzar` call passed that launch's `--meta` path, when exactly one agent did, and `root` otherwise. Unknown worker roles remain null until a task supplies one.

```text
Event = {
  id: string, runId: uuid, agentId: string, parentAgentId: string | null,
  role: orchestrator | exploration | implementation | integration | review | null,
  provider: string, model: string | null, effort: string | null,
  timestamp: RFC3339, receivedAt: RFC3339, timestampSource: provider | received,
  kind: message | tool_use | tool_result | result | status,
  content: Message | ToolUse | ToolResult | Result | Status
}
Message = { speaker: user | assistant | system, text: string, provisional: boolean }
ToolUse = { callId: string, name: string, inputSummary: string }
ToolResult = { callId: string, output: string, isError: boolean }
Result = { scope: turn | worker, outcome: succeeded | failed | timed_out | canceled, summary: string | null, exitCode: integer | null }
Status = { state: starting | running | idle | awaiting_input | completed | failed | timed_out | canceled | interrupted | unknown, detail: string | null }
```

Thread role means assignment role. Message speaker identifies who wrote a message. Provider status uses effective model/effort when verified, requested values otherwise. Use provider timestamp when present, receipt time otherwise. Tool arguments, results and fallback text are redacted and bounded after parsing: `inputSummary` to 4 KiB, `output` and `text` to 64 KiB, cut at a character boundary. These projection limits are separate from the 16 MiB NDJSON line read limit in [ADR 0010](../decisions/0010-jsonl-tail-and-correlation.md). Keep control requests out of transcript payloads and omit provider reasoning and raw diagnostics. A provisional text update reuses its event ID and supersedes the earlier content. A later canonical message replaces the provisional through that same ID. Every replacement has a new transport sequence.

Example full event:

```json
{"id":"message:1","runId":"11111111-1111-4111-8111-111111111111","agentId":"root","parentAgentId":null,"role":"orchestrator","provider":"claude","model":"haiku","effort":"low","timestamp":"2026-12-02T18:00:00Z","receivedAt":"2026-12-02T18:00:00Z","timestampSource":"provider","kind":"message","content":{"speaker":"assistant","text":"Inicio el trabajo.","provisional":false}}
```

| Source example | Normalized fields and join |
| --- | --- |
| Hosted Claude stream `assistant.message.content[]` text | `message {speaker:"assistant",text:"Inicio el trabajo.",provisional:false}` for root, envelope UUID + block index. Replay echoes dedup by UUID. |
| Native Claude subagent `Read` block | `tool_use {callId:"tool_read",name:"Read",inputSummary:"README.md"}`. Link sidecar `toolUseId` to Agent call, or stream `parent_tool_use_id`. Join the tool result by call ID. Use `run_id` for repeated native task activity when provided. |
| Claude CLI worker `system/init` then `result` | `status {state:"running",detail:null}`, then `result {scope:"turn",outcome:"succeeded",summary:"Listo",exitCode:null}` for the worker UUID. Join worker-owned session from `session_id`. |
| Codex rollout `response_item.function_call_output` | `tool_result {callId:"call_1",output:"Hecho",isError:false}`. Join rollout `session_meta.payload.id` to stdout thread ID. Prefer stdout in the live view and collapse alternative projections by verified native IDs. |
| Kimi stdout `role:"assistant"`, then wire `tool.result` | `message {speaker:"assistant",text:"Reviso los datos.",provisional:false}` then a correlated tool result when available. Locate wire after `session.resume_hint.session_id`. |
| Antigravity `step_update` with `step_index` | `message {speaker:"assistant",text:"Procesado",provisional:true}` keyed by conversation and step. Finalize on the terminal step update. The database supplies only verified metadata in v1. |
| Unregistered worker stdout | `message {speaker:"system",text:"Salida del trabajador",provisional:false}`. Attach by the supervisor launch ID. |

Transcripts use polling with offsets and validated source identities. When a stable event ID is missing, use source identity and byte offset for that source. Never merge across sources on text similarity. Serve canonical provider IDs first, use a secondary source to fill gaps or enrich metadata, and keep the live source as the sole content projection when the secondary lacks stable cross-source keys. A process exit is the terminal worker authority. A provider result closes a turn. Native task notifications or sidecars close native tasks. Unknown source records are ignored with bounded diagnostics. See [ADR 0010](../decisions/0010-jsonl-tail-and-correlation.md).

## Provider source locations

- The hosted root conversation comes only from the host's stdout. The host requests no partial messages and reads no root session JSONL, so root events are never provisional.
- Claude root transcript is `<CLAUDE_CONFIG_DIR or ~/.claude>/projects/<cwd-slug>/<session-id>.jsonl`. Derive the slug from the canonical launch cwd as in E2c §1, verify by session ID, and use bounded verified UUID lookup when the slug misses. Native tasks add `<session-id>/subagents/agent-<id>.jsonl` and the matching `.meta.json` beneath that project directory. The worker CLI uses its own distinct session ID.
- Codex uses `<CODEX_HOME or ~/.codex>/sessions/YYYY/MM/DD/rollout-*.jsonl`. Search the launch date and neighboring dates only, and verify exact thread ID in `session_meta.payload.id`. Compressed or paged formats fall back to owned stdout in v1.
- Kimi uses `<KIMI_CODE_HOME or ~/.kimi-code>/sessions/<workspace>/<session-id>/agents/main/wire.jsonl`. Verify the ID and project against the hint and session state. Owned stdout supplies live text before the hint.
- Antigravity uses a read-only `~/.gemini/antigravity-cli/conversations/<conversation-id>.db` lookup by verified `trajectory_meta.cascade_id`. Open it only with the URI `file:<path>?mode=ro&immutable=1`, or on a temporary copy, as the [foreign SQLite rule](../general.md) requires. A read failure leaves the metadata unknown. Use stdout for the live transcript and leave opaque BLOB fields uninterpreted.

The provider module resolves and validates each vendor location. Only app-owned runs and verified attached workers can publish source content. Ignore ambiguous hits, path traversal and arbitrary paths suggested by transcripts.
