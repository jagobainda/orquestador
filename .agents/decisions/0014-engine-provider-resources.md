# Engine provider resources

## Context

Kimi and Antigravity read provider templates by path. The runtime skill must only carry orchestration Markdown.

## Decision

Embed the provider-owned Kimi Markdown and Antigravity JSON as engine build resources. Materialize byte-identical copies under versioned resources in the selected data root when `lanzar` uses them, using atomic staging and absolute argv paths. `comando` prints the same paths without writing them.

The adapter declares these resources in `ProcessSpec.resources` under `LaunchRequest.resources_dir`, and the supervisor materializes them.

## Consequences

Portable executables carry required templates. No writes in skill clones or vendor homes. Differential tests compare resource path slots and assert the resulting file bytes.
