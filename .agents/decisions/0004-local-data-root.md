# Local data root

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): rejecting overlap with the legacy Python directory no longer applies.

## Context

Live Python history uses a distinct directory and must remain readable by the legacy tool. WebView2 creates its own profile.

## Decision

Use %LOCALAPPDATA%\\OrquestadorDesktop or ORQ_DATA_DIR. Resolve it in the engine, shared by CLI and app. Reject overlap with the legacy directory. Install binaries to %LOCALAPPDATA%\\Programs\\OrquestadorDesktop and use com.orquestador.desktop for the Tauri identifier.

## Consequences

Installation, browser profile and application state live in separate directories, so neither uninstall nor a WebView2 reset touches data. Uninstall preserves data. Explicit CLI path overrides still work.
