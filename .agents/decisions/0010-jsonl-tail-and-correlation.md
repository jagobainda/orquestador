# JSONL tail and source correlation

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the viewer's polling, launch joins and live view no longer exist. Adapter parsing and the line limits remain.

## Context

Windows file watcher notifications can lag live appends. Multiple vendors emit overlapping live and persisted projections.

## Decision

Poll active files and discovery directories every 400 ms. Read from the last offset to EOF, retain partial UTF-8 records until LF, accept CRLF and detect truncation or replacement using file identity. Read NDJSON lines, including the hosted Claude stdout, up to 16 MiB, because protocol lines such as `initialize` exceed 50 KiB. Discard a longer line up to the next LF with a bounded diagnostic. Bound batch sizes. Projection limits after parsing are separate and live in the [normalized event contract](../contracts/normalized-event.md). Join external launches by private launch ID and verified vendor session ID, and native children by call and task IDs. Live stdout is primary except where native disk supplies the transcript. Add Codex exec --json so a verified thread ID is emitted early. Treat Kimi's late session hint and Antigravity's opaque SQLite as metadata enrichment.

## Consequences

A polling tick introduces bounded latency. Dedup by provider identity and stable event keys, using source-local offsets only as fallback. P-095 and related Codex stdout/metadata differ deliberately. Unknown formats still show bounded process status and text.

[ADR 0025](0025-transcript-attribution-and-dedup.md) refines replacement detection, deduplication and the per-provider keys.
