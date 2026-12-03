# Desktop window lifecycle

## Context

Closing the window must not stop an active run by accident, and isolated tests must not create the real WebView2 profile.

## Decision

Closing the window hides it to the tray only while a run is active; otherwise it exits. "Salir" asks for confirmation only while a run is active. A second instance focuses the first. `on_new_window` denies every window, same origin included, so Markdown `target="_blank"` links stay inert. When `WEBVIEW2_USER_DATA_FOLDER` is set, the desktop passes it to Tauri as `data_directory`; otherwise it keeps the default `com.orquestador.desktop` profile.

## Consequences

The server exposes run activity to the desktop shell. Tests and the smoke point the variable at a temporary folder.
