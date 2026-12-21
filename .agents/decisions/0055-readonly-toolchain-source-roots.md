# Read-only toolchain source roots

## Context

The Antigravity CLI soft-denies requests it cannot approve in headless mode. The read-only reviewer already uses `request-review`. In real runs, an out-of-workspace `read_file` produced a tool error and a successful CLI exit with no final response. Orquestador correctly recorded it as a permission failure. One worker needed Rust standard-library sources and another needed a sibling worktree. The CLI documents approval settings but provides no separate mode that guarantees a response after this denial.

## Decision

Extend the readable directories for Antigravity workers in read-only mode. With a `Cargo.toml` file at the project root, look for `lib/rustlib/src` beneath the reported Rust sysroot. The supervisor runs `rustc --print sysroot` from PATH in the project directory with a five-second timeout and `RUSTUP_AUTO_INSTALL=0` so Rustup uses the project's toolchain without installing it. A failed or timed-out probe skips the standard-library sources. Discover `registry/src` independently beneath `CARGO_HOME`, or beneath `~/.cargo` when the variable is unset or empty. [ADR 0046](0046-readable-skill-roots.md)

Require both base paths to be local and absolute. Skip relative `CARGO_HOME` values and reject UNC, verbatim UNC, device prefixes and `..` components before any lookup of those paths. Resolve each candidate and require its canonical path to match the expected source directory beneath the canonical local base. Append the normalized paths of existing source directories after the skill roots and before explicit extra directories, with the existing deduplication and permission profile.

Reject a global `read_file(*)` allow rule because it can expose credentials and exceeds the scope of ADR 0046. The engine grants only the two source subtrees, so `~/.cargo/credentials.toml` and the rest of the Cargo and Rustup homes stay outside the added roots. The orchestrator must list required sibling worktrees and external repositories explicitly in `add_dir`. The Git common directory does not grant access to sibling worktree source files.

Kimi Code 2.8.1 accepts absolute paths outside the workspace for `Read`, subject to its own sensitive-file checks. Its tool runner converts path failures into tool results. The evidence supports keeping Kimi's existing directory selection.
