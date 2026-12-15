# Orquestador Desktop

Read the entire `C:\Users\Jagoba\.claude\skills\always\SKILL.md` before editing. Include its path and the no-comments rule in every worker brief. Follow the [general rules](.agents/general.md).

## Mandatory rule: no comments in code

Never write a single comment in source code: no `//`, `/* */`, JSDoc `/** */`,
`<!-- -->` in HTML/Astro templates, `{/* */}` in JSX, `#`. This includes tests,
config files and scripts.

- If a comment would excuse or explain confusing code, fix the code instead in
  the simplest way (rename, extract, simplify).
- If it would record a technical decision that is not obvious from the code, add
  a short ADR in [.agents/decisions/](.agents/decisions/README.md) instead.
- When you change code that carries an existing comment, remove the comment.

Why: agents read comments instead of the code, trust them and stop reviewing the
code critically, so bugs that contradict a comment go unnoticed. Details in
[.agents/general.md](.agents/general.md).

## Architecture

A Rust workspace isolates the pure domain in `orq-core`. The engine shares provider adapters, SQLite storage and process ownership between the `orq` CLI and axum. Axum serves one React + TypeScript + Vite Providers page with Tailwind CSS 4 and `@tailwindcss/vite`. Tauri 2 opens that same page over loopback. The Claude Code plugin in `claude-plugin/` runs `orq lanzar` for Codex, Antigravity and Kimi workers as native subagents. Playwright exercises the installed interfaces with synthetic fixtures and fake CLIs. Inno Setup packages the Windows executables.

- [Architecture and allowed dependencies](.agents/architecture.md)
- [Design: theme, tokens, color, accessibility and UI rules](DESIGN.md)
- [Provider addition and removal](.agents/adding-a-provider.md)
- [Architecture decisions](.agents/decisions/README.md)
- [CLI contract](.agents/contracts/orq-cli.md), [HTTP contract](.agents/contracts/http-api.md) and [Claude Code plugin contract](.agents/contracts/claude-code-plugin.md)

## Commands after scaffolding

Run from the repository root in PowerShell. Install and lock dependencies in phase 0. Build the frontend before compiling the workspace with embedded assets.

| Check | Command |
| --- | --- |
| Rust format | `cargo fmt --all -- --check` |
| Rust lint | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Rust tests, including the provider contract | `cargo test --workspace --locked` |
| Web format | `npm --prefix web run format:check` |
| Web lint | `npm --prefix web run lint` |
| Web typecheck | `npm --prefix web run typecheck` |
| Web tests | `npm --prefix web test` |
| Web assets | `npm --prefix web run build` |
| Workspace build | `cargo build --workspace --locked` |
| Desktop build | `npm --prefix web run tauri:build` |
| Python differential parity | `cargo test --locked -p orq-cli --test parity -- --include-ignored` |
| Plugin manifest | `claude plugin validate claude-plugin/orquestador` |
| Plugin typecheck | `npx --prefix web tsc -p claude-plugin/orquestador` |
| Plugin tests | `claude plugin test claude-plugin/orquestador` |
| Web end-to-end | `npm --prefix e2e test` |
| Tauri smoke | `npm --prefix e2e run test:desktop` |
| Installer smoke | `npm --prefix e2e run test:installer` |
| Skill smoke | `npm --prefix e2e run test:skill` |
| Unsigned setup | `.\scripts\build-release.ps1 -Version 0.9.10 -Installer` |

The differential suite requires Python and `ORQ_PYTHON_SKILL_DIR` pointing to a read-only copy of the authoritative Claude skill. It supplies explicit temporary configuration, database and fixture paths. See the [parity contract](.agents/contracts/orq-cli.md#verification) for normalization rules.

- Build `web` before the end-to-end suites, because the server embeds the built assets.
- The end-to-end, desktop and installer suites honor `CARGO_TARGET_DIR`.
- `test:desktop` runs `tauri:build` itself and fails while another app instance is open, since the single instance focuses it and the test copy exits.
- The plugin typecheck needs the declarations that an interactive `claude --plugin-dir claude-plugin/orquestador` session writes to `claude-plugin/orquestador/.claude-plugin/types/`. They are not committed.
- Vitest fails when the working directory has a lowercase drive letter (`c:\…`, the Bash default). Run web commands from PowerShell or after `cd web`.
- `test:installer` includes the release build, then installs and uninstalls on this machine. It stops without touching anything if a real installation exists. Run it at most once per change set.
