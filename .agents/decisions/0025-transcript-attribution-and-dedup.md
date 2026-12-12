# Transcript attribution and dedup

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

Adapters emit `ObservedEvent{dedup_key, event}` with worker-local IDs. Dedup keys are not persisted, the UI indexes transcript frames only by `id`, and stable Rust does not expose Windows file IDs. NTFS tunneling keeps the creation time across an atomic replace.

## Decision

- Claude dedups stdout and disk by envelope UUID plus block index. A child without a caller link is parented to the agent that owns the transcript. A single-field tool input is summarized as its text value, other inputs as compact JSON. The transcript lookup tries the cwd slug, then a bounded search for a unique session UUID, ignoring ambiguous hits. A relative `CLAUDE_CONFIG_DIR` is ignored. Metadata reads at most 64 MiB of stdout. The viewer takes a native `Agent` role from `subagent_type`.
- Codex keys stdout events `<thread>:<item>` and rollout records `<thread>:<ordinal>`, falling back to `<source>:<offset>`. Reasoning, todo lists, `turn_context`, developer messages and the rollout's duplicate `agent_message` are ignored.
- One viewer thread per hosted run polls every 400 ms. It reads canonical `workers/<launchId>.json` records that are regular, non-reparse files of at most 1 MiB, plus `plan.json`. Each launch keeps one `TranscriptContext` for its sources, refreshed on record change and every 4 s until terminal.
- A tail keeps the committed line-start offset, reads at most 4 MiB per tick and holds no handle between ticks. Replacement is detected when the length drops below the read position or the first 1 KiB differs from the remembered head; the tail then rereads from 0.
- A launch event ID becomes `launch:<launchId>/<id>`. An event whose `dedup_key` was already seen for that worker is dropped. Events are coalesced by ID per tick and published only when their fingerprint differs: the canonical JSON without `receivedAt`, and without `timestamp` when its source is `received`. Fingerprints and the tree are seeded from the store, so a restart republishes nothing unchanged.
- The launch record is the only state authority for `launch:*`. Host `Task` links set parent and role, and terminal host `State` settles `root`.

## Consequences

A replacement that keeps the first KiB and is not shorter continues at the old offset, where stable keys still collapse duplicates. An in-place rewrite is detected, which a file ID would miss. A provisional event split across a 4 MiB batch can be republished once after a restart. Dedup key sets grow with the transcript.
