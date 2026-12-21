# Read-only toolchain source roots

## Context

The Antigravity CLI soft-denies requests it cannot approve in headless mode. The read-only reviewer already uses `request-review`. In real runs, an out-of-workspace `read_file` produced a tool error and a successful CLI exit with no final response. Orquestador correctly recorded it as a permission failure. One worker needed Rust standard-library sources and another needed a sibling worktree. The CLI documents approval settings but provides no separate mode that guarantees a response after this denial.

## Decision

Extend [ADR 0046](0046-readable-skill-roots.md) for read-only Antigravity workers. With a `Cargo.toml` file at the project root, look for `lib/rustlib/src` beneath the sysroot reported by `rustc --print sysroot` and `registry/src` beneath `CARGO_HOME` (or `~/.cargo` when unset or empty). Append existing source directories after the skill roots and before explicit extra directories. Use the existing deduplication and permission profile. Resolve each candidate to check that it stays at the expected source path beneath its base. Skip missing or redirected sources and keep Cargo discovery independent of the Rust compiler probe.

Reject a global `read_file(*)` allow rule because it can expose credentials and exceeds the scope of ADR 0046. The engine grants only the two source subtrees, so `~/.cargo/credentials.toml` and the rest of the Cargo and Rustup homes stay outside the added roots. The orchestrator must list required sibling worktrees and external repositories explicitly in `add_dir`. The Git common directory does not grant access to sibling worktree source files.

Kimi Code 2.8.1 accepts absolute paths outside the workspace for `Read`, subject to its own sensitive-file checks. Its tool runner converts path failures into tool results. The evidence supports keeping Kimi's existing directory selection.
