# Readable skill roots

## Context

Read-only Antigravity and Kimi workers run with restricted filesystem permissions, while orchestrator briefs require workers to read `SKILL.md` files installed under `~/.claude/skills` or `~/.agents/skills`. Previously Antigravity added only `~/.claude/skills` and Kimi added neither, so read-only workers failed with headless permission denials when briefs referenced `~/.agents/skills`.

## Decision

- Both Antigravity and Kimi adapters append `~/.claude/skills` and `~/.agents/skills` (resolved from the user's home directory) via `--add-dir`, each only when it exists as a directory, deduplicated with the rest and ordered as `scratch`, `~/.claude/skills`, `~/.agents/skills`, `extras`.
- The same behavior applies uniformly to `orq comando`, `orq lanzar` and the Claude Code plugin (which calls `orq lanzar`).
- Adapters do not parse arbitrary paths out of briefs and do not grant access to the rest of `~/.agents` or any credential directories.

## Consequences

Read-only Antigravity and Kimi workers can read installed skills in both standard roots without manual `--add-dir` flags and without exposing unrelated files or secrets outside the `skills` subdirectories.
