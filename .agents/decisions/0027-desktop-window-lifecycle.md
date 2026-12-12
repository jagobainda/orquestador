# Desktop window lifecycle

Partly superseded by [ADR 0038](0038-providers-only-interface.md): there is no tray and no active run, so closing the window quits.

## Context

Closing the window must not stop an active run by accident, and isolated tests must not create the real WebView2 profile.

## Decision

Closing the window while any project has an active run hides it to the tray. With no active runs, closing exits. "Salir" asks for confirmation while any project has an active run. A second instance focuses the first. `on_new_window` denies every window, same origin included, so Markdown `target="_blank"` links stay inert. When `WEBVIEW2_USER_DATA_FOLDER` is set, the desktop passes it to Tauri as `data_directory`; otherwise it keeps the default `com.orquestador.desktop` profile.

## Consequences

`ServerActivity::has_active_run()` exposes whether any project has an active run. Tests and the smoke point the variable at a temporary folder.
