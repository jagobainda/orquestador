# Orquestador Desktop architecture

## Layout and ownership

| Location | Responsibility |
| --- | --- |
| `crates/orq-core` | Pure configuration and validation, selection and evidence scoring, quota calculations, plan validation, progress estimation, execution types, worker roles and normalized events. Shared helpers: half-to-even decimal rounding, diagnostic text formatting (`text`), UTC RFC 3339 timestamps (`time`) and the secret pattern used for validation and redaction. Validation receives adapter descriptors as data. |
| `crates/orq-engine` | Shared synchronous engine. `store` owns paths, config, SQLite history and the replacement and recovery of the data set. `providers` owns the provider trait, registry, resources, vendor protocols and transcript normalization. `supervisor` owns executable resolution, safe spawning, logs and cancellation. The crate composes use cases for both entry points. |
| `crates/orq-cli` | Binary `orq`. Spanish clap surface, UTF-8 output and exit-code mapping. |
| `crates/orq-server` | Library and web binary. Authentication, the providers API and routing. Axum serves the embedded Vite assets. |
| `src-tauri` | Windows desktop binary: single instance, navigation lock and title bar. Closing the window quits. |
| `web` | React + TypeScript frontend with one Providers page. A single same-origin client under `src/api` handles HTTP. UI state and rendering live under `src/app` and `src/features/providers`, tokens under `src/styles`. |
| `claude-plugin` | Local Claude Code marketplace with the `orquestador` plugin, a TypeScript hooks module that runs `orq lanzar` for native worker subagents ([plugin contract](contracts/claude-code-plugin.md)). |
| `e2e` | Playwright, synthetic data and fake Windows CLIs. |
| `installer`, `scripts`, `skill/orquestador` | Inno setup, release scripts and the Markdown runtime skill. |

Workspace edges are `cli → engine, core`, `server → engine, core`, `engine → core`, `desktop → server`. The core has no workspace dependency. The provider trait sits in the engine because probing, quota and transcript discovery involve I/O. Core sees only provider-neutral descriptors and typed inputs. Web knows the [wire contract](contracts/http-api.md) and uses browser APIs in both modes. The plugin has no npm dependencies: it imports only the `claude-code` hooks API and its own modules, and reaches the app only by running `orq`.

Phase 6 checks `cargo tree -p orq-core --target all -e normal,build,dev` for direct and transitive axum, tokio, Tauri, rusqlite/SQLite and provider code. Use `cargo metadata --locked --format-version 1 --all-features` to enumerate workspace edges and verify the whitelist and acyclic graph. Search code in core, store, server and web for provider-specific dispatch. Provider identity and executable and quota allowlists come from adapter descriptors.

## Runtime flow

1. The user runs the `orquestador` skill in Claude Code: the terminal, VS Code or the desktop app. The skill calls `orq` for configuration, quotas, selection, history and plan validation.
2. For a Codex, Antigravity or Kimi task the orchestrator calls the Agent tool with the type `orquestador:<provider>` and a JSON header. Claude Code shows the subagent in its Agent map.
3. The plugin answers that subagent's turns without the model. It runs `orq lanzar --brief=- --progreso` and shows each progress line in the subagent. See [ADR 0039](decisions/0039-workers-as-native-subagents.md).
4. The supervisor owns the job, captures stdout and stderr and updates metadata. While the worker runs, the registered adapter locates its transcript and normalizes it into the [events](contracts/normalized-event.md) that `--progreso` prints. At the end `orq` writes the report and prints the final meta.
5. The plugin returns the report and a status line as the subagent's result. An aborted subagent runs `orq cancelar` and ends `orq`, whose Job kills the worker tree.

## Startup and data

- CLI from PATH: `orq --help` or `orq <command>`. This works standalone without starting the app.
- Browser: `orq-server [--port <u16>]` tries `127.0.0.1:4317` when no port is configured and uses an ephemeral loopback port if occupied. It prints one line with the one-time launch link for the bound port. See the [server startup contract](contracts/http-api.md#server-startup). An installed machine runs `orq-server` from PATH. A cold source checkout first runs `npm --prefix web run build` then `cargo run --locked -p orq-server`.
- Desktop: run the installed application or use `cargo run --locked -p orquestador-desktop` after building the web assets. Tauri starts the same server on an ephemeral port and creates a single external webview. Rebuild Vite assets for frontend changes. A server holds a separate lifetime lock for the selected data root, so a second server on the same root exits with an error before binding.
- Plugin: add `claude-plugin` as a local marketplace and install `orquestador`, or name `claude-plugin/orquestador` in `CLAUDE_CODE_PLUGIN_DIRS`. Its `orqPath` option names the `orq` executable.
- The standalone CLI and both app modes use `ORQ_DATA_DIR` or `%LOCALAPPDATA%\OrquestadorDesktop`. Binaries install to `%LOCALAPPDATA%\Programs\OrquestadorDesktop` and the WebView2 profile uses `com.orquestador.desktop`. CLI scratch paths remain explicit. Data root, cache, backup and replacement behavior are in the [data contract](contracts/data.md).

## Boundaries

The server binds IPv4 loopback, validates Host and Origin and uses a startup token exchange that hands the page an origin-bound session secret, sent as `X-Orq-Session` ([ADR 0030](decisions/0030-origin-bound-session.md)). The browser has no Tauri IPC capabilities. Every response carries the exact CSP and security headers of the [HTTP contract](contracts/http-api.md#authentication). `src-tauri` uses the webview's `on_navigation` and `on_new_window` handlers to deny any URL outside `http://127.0.0.1:<port>`, so external links never open in or from the desktop window. The app reads external provider data without modifying it. Executable validation, private Windows Jobs, redaction and bounded diagnostics protect process and data boundaries. The plugin spawns `orq` without a shell and passes every option as `--key=value`. Provider quota probes are explicit CLI operations. The Providers page reads observation snapshots without probing on view. See the [security ADRs](decisions/README.md) and the [HTTP contract](contracts/http-api.md).

## Design

`web/src/styles/theme.css` owns the single Tailwind CSS 4 `@theme`. Vite integrates it with `@tailwindcss/vite`. Use the dark Claude gray material with paired shadows in cards and controls, text-visible state and Claude orange for state and focus only. Components use semantic utilities. Provider descriptors may provide a decorative marker color and plain-text icon under the contract. The server validates color values and conveys the label independently. Custom CSS is limited to `color-scheme: dark`, the `prefers-contrast: more` shade override and the validated provider marker, which needs a runtime CSS custom property. See [DESIGN.md](../DESIGN.md).
