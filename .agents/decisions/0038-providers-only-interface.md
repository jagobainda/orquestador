# Providers-only interface

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): keeping the replacement primitive for `orq migrar` no longer applies.

## Context

Claude Code in the terminal, VS Code and the desktop app already hosts the orchestrator session, with native questions, permissions, interruption and an Agent map of subagents. The app duplicated that host: a stdio protocol client, a transcript viewer, a WebSocket timeline, interaction cards, pause, projects and its own run store. It depended on undocumented CLI protocol behavior and kept workers launched by `orq lanzar` outside Claude Code's own views. The [Claude Code plugin](0039-workers-as-native-subagents.md) now shows those workers as native subagents.

## Decision

- The web and desktop interface is one Providers page. The server keeps `GET /auth`, `GET` and `PATCH /api/v1/providers` and the embedded assets, with no WebSocket and CSP `connect-src 'self'` ([HTTP contract](../contracts/http-api.md)).
- Remove hosted runs and everything that served only them: the orchestrator host, questions and permissions, pause, the viewer and live tree, the conversation, recent projects and the folder picker, the history and data pages, the orchestrator model catalog, `app.sqlite3`, and the hosted run handoff (`ORQ_APP_RUN_ID`, `ORQ_APP_RUN_DIR`, `runs/<run>/plan.json` and `workers/*.json`).
- Remove ZIP export and import. Keep the replacement and recovery primitive for `orq migrar`, the provider toggle and server startup.
- Keep each adapter's `transcript_sources` and `normalize`, now used by `orq lanzar --progreso` ([normalized event contract](../contracts/normalized-event.md)).
- The desktop window has no tray. Closing it quits. It keeps the single instance, the navigation lock, `on_new_window` denied and `WEBVIEW2_USER_DATA_FOLDER`.

## Consequences

Data moves between machines by copying `proveedores.json`, `politica.json` and `historico.sqlite3` with the app and every `orq` process closed. `orq stats` and `orq historial` replace the history page. Recent projects, pause, questions and permissions inside the app and the live tree have no replacement in the app. Existing data roots keep `app.sqlite3` and `runs/`; nothing reads or removes them. The desktop and installer smokes probe `/api/v1/providers` as the authenticated request.

This ADR supersedes ADRs 0021, 0023, 0025, 0026, 0029, 0032, 0034, 0035 and 0036. It supersedes in part:

- 0001: the host in the server.
- 0002: the WebSocket client, the folder-picker hook and the tray.
- 0003 and 0030: WebSocket tickets and the `ws://` CSP source.
- 0005: the separate app SQLite file.
- 0006: the ZIP archive, export and import. Replacement, recovery and the schema shape check remain for migration.
- 0007: the generic viewer fallback. The generic adapter remains.
- 0008: the app launch ID as viewer correlation and the live view.
- 0009: the hosted orchestrator spawn and nested hosted jobs.
- 0010: the viewer's polling, launch joins and live view. Adapter parsing and the line limits remain.
- 0012: the hosted run handoff row.
- 0015: the typography plugin and its token bridge.
- 0018: Markdown rendering. The navigation lock, CSP and redaction remain.
- 0019: the hosted orchestrator and the toggle scope notice.
- 0027: the tray and the active-run rules.
- 0028: the import base revision.
- 0031: the hosted session's permission mode and warning. The skill's `--sin-sandbox-autorizado` rule remains.
