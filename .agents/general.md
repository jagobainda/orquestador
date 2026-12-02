# General rules

Read `C:\Users\Jagoba\.claude\skills\always\SKILL.md` in full before editing and apply it throughout. Preserve the project's established architecture and syntax. Reuse existing behavior and maintained libraries. Keep changes small and remove duplication. Include the skill path and the exact code rule in each worker brief.

Executable code is the evidence for behavior. Comments can become stale and cause reviewers to trust claims that the implementation contradicts. Make names, data shapes and operations clear at the call site. Put non-obvious decisions and their trade-offs in a short [ADR](decisions/README.md). The [mandatory rule](../AGENTS.md#mandatory-rule-no-comments-in-code) covers all code, tests, configuration and scripts. Tool-required directives such as Rust attributes, Inno preprocessor directives and shebangs are allowed.

Use English for identifiers, commits, documentation and ADRs. Use Spanish for interface copy and messages `orq` presents to the orchestrator. Keep the existing Spanish CLI vocabulary and serialized legacy field names as compatibility requirements.

Automatic tests use fake CLIs, temporary `ORQ_DATA_DIR` and isolated synthetic or sanitized fixtures. They consume zero provider quota. Live provider smoke tests require explicit user authorization. Keep real CLI transcripts, credentials and historical databases out of the repository.

Orquestador Desktop and `orq` have read-only access to `~/.claude`, `~/.codex`, `~/.kimi-code` and `~/.gemini`. Vendor CLIs manage their own sessions. Open any SQLite file the app does not own, such as Antigravity conversations or the legacy history, only through the URI `file:<path>?mode=ro&immutable=1` or on a temporary copy. Never open it with `mode=ro` without `immutable=1`, because SQLite can then create `-wal` and `-shm` files beside it. Write app files only under the data root, run scratchpads, or explicit destinations. Treat the legacy history and both installed skill clones as read-only throughout development. Skill cutover requires explicit user confirmation in phase 7. Commit and push only by request.
