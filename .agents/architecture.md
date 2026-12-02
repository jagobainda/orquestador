# Orquestador Desktop architecture

## Layout and ownership

| Location | Responsibility |
| --- | --- |
| `crates/orq-core` | Pure configuration and validation, selection and evidence scoring, quota calculations, plan validation, execution types and normalized events. Neutral projection types for app runs (`Project`, `Run`, `Worker`, `RunEventFrame` and their state and role enums), shared by `orq-engine::store::app` and `orq-server`. Shared helpers created once in phase 0: Python-compatible half-to-even decimal rounding (P-009) and the legacy secret pattern used for validation and redaction. Validation receives adapter descriptors as data. |
| `crates/orq-engine` | Shared synchronous engine. `store` owns paths, config, SQLite, import/export and UI run records. `providers` owns the provider trait, registry, resources and vendor protocols. `supervisor` owns executable resolution, safe spawning, logs and cancellation. The crate composes use cases for both entry points. |
| `crates/orq-cli` | Binary `orq`. Spanish clap surface, UTF-8 output and exit-code mapping. |
| `crates/orq-server` | Library and web binary. `host` owns the orchestrator trait and lifecycle, `viewer` owns live tail and correlation, and the HTTP/WS modules own authentication, server-only response types and routing over the core projection types. Axum serves Vite assets. |
| `src-tauri` | Windows desktop binary, Rust folder picker, tray, close-to-hide, single instance and navigation lock. It supplies the native picker hook. |
| `web` | React + TypeScript frontend. A single same-origin client under `src/api` handles HTTP and WS. UI state and rendering live under `src/features`, tokens under `src/styles`. |
| `e2e` | Playwright, synthetic data and fake Windows CLIs. |
| `installer`, `scripts`, `skill/orquestador` | Inno setup, release scripts and the Markdown runtime skill. |

Workspace edges are `cli → engine, core`, `server → engine, core`, `engine → core`, `desktop → server`. The core has no workspace dependency. The host trait sits in the server because it models app-owned sessions. The provider trait sits in the engine because probing, quota and transcript discovery involve I/O. Core sees only provider-neutral descriptors and typed inputs. Web knows the [wire contract](contracts/http-ws-api.md) and uses browser APIs in both modes.

Phase 6 checks `cargo tree -p orq-core --target all -e normal,build,dev` for direct and transitive axum, tokio, Tauri, rusqlite/SQLite and provider code. Use `cargo metadata --locked --format-version 1 --all-features` to enumerate workspace edges and verify the whitelist and acyclic graph. Search code in core, store, server and web for provider-specific dispatch. Provider identity and executable and quota allowlists come from adapter descriptors. The `host/claude` module speaks the hosted Claude protocol and receives provider information via the engine.

## Runtime flow

1. Axum validates and canonicalizes the selected local project directory. The web user supplies a path. Tauri invokes its native picker through a Rust hook. Starting a run records the project, app run UUID and a host-owned scratch directory. The host checks availability of the installed skill before sending the prompt.
2. The hosted orchestrator receives prompts and follow-ups over stdin. Its streamed responses feed the root timeline. Questions and permissions become pending run interactions, answered through the orchestrator chat in both modes.
3. The host joins native child streams, task lifecycle and verified transcript metadata to originating tool calls. An orchestrator tool may call `orq lanzar`. Run context in the child environment lets the supervisor publish a private launch record, as the [hosted run handoff](contracts/data.md#hosted-run-handoff) specifies. Preserve the assignment ID when present and join the validated plan snapshot for phase and owned files, and use stored task, launch and selection metadata for role, report and motive when known. Match a validated explicit launch reference when available, otherwise parent the worker to the run root.
4. The supervisor owns the job, captures stdout and stderr, updates metadata and publishes runtime state. The registered adapter locates the right transcript and decodes observations. The viewer tails validated sources, normalizes and deduplicates events, assigns a per-run sequence and persists the redacted projection. The WebSocket replays missed events by cursor and streams updates. React draws the tree and transcript. Worker tool calls are expandable. Interaction endpoints target the root session.
5. The process owner determines worker termination. Output or end of turn alone changes the transcript state. Reopening historical runs reads the stored projection. A backend restart marks interrupted hosted runs and offers the host's manual resume command when a session reference was confirmed.

## Startup and data

- CLI from PATH: `orq --help` or `orq <command>`. This works without an app or Python runtime.
- Browser: `orq-server [--port <u16>]` binds `127.0.0.1:4317` by default and prints one console line with the one-time launch link, as the [server startup contract](contracts/http-ws-api.md#server-startup) specifies. An installed machine runs `orq-server` from PATH. A cold source checkout first runs `npm --prefix web run build` then `cargo run --locked -p orq-server`.
- Desktop: run the installed application or use `cargo run --locked -p orquestador-desktop` after building the web assets. Tauri starts the same server on an ephemeral port and creates a single external webview. Rebuild Vite assets for frontend changes. Closing the window with an active run hides it in the tray. The tray offers only showing the window and quitting. Quitting with active runs requires confirmation and performs controlled shutdown. Closing a browser tab leaves the run active. A server holds a separate lifetime lock for the selected data root, so a second server on the same root exits with an error instead of reconciling live runs.
- The standalone CLI and both app modes use `ORQ_DATA_DIR` or `%LOCALAPPDATA%\OrquestadorDesktop`. Binaries install to `%LOCALAPPDATA%\Programs\OrquestadorDesktop` and the WebView2 profile uses `com.orquestador.desktop`. CLI scratch paths remain explicit. Hosted runs, the portable ZIP allowlist, legacy source paths, cache and backup behavior are in the [data contract](contracts/data.md).

## Boundaries

The server binds IPv4 loopback, validates Host and Origin for HTTP and WS and uses a startup token exchange and an HttpOnly cookie. The browser has no Tauri IPC capabilities. Every response carries the exact CSP and security headers of the [HTTP contract](contracts/http-ws-api.md#authentication). `src-tauri` uses the webview's `on_navigation` and `on_new_window` handlers to deny any URL outside `http://127.0.0.1:<port>`, so external links never open in or from the desktop window. File operations validate canonical roots and import shape. The app reads external provider data without modifying it. Executable validation, private Windows Jobs, a redacted projection and bounded diagnostics protect process and data boundaries. Provider quota probes are explicit CLI operations. The Providers panel reads observation snapshots without probing on view. See the [security ADRs](decisions/README.md) and the [HTTP contract](contracts/http-ws-api.md).

## Design

`web/src/styles/theme.css` owns the single Tailwind CSS 4 `@theme`. Vite integrates it with `@tailwindcss/vite`. Use the dark Claude gray material with paired shadows in navigation and controls, inset high-contrast transcripts, text-visible state and Claude orange for state and focus only. Components use semantic utilities. Provider descriptors may provide a decorative marker color and plain-text icon under the contract. The server validates color values and conveys the label independently. Custom CSS is limited to the Tailwind typography token bridge, the `prefers-contrast: more` shade override and the validated provider marker, which needs a runtime CSS custom property. See [DESIGN.md](../DESIGN.md).
