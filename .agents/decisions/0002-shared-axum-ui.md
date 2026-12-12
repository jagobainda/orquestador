# Shared axum UI

Partly superseded by [ADR 0038](0038-providers-only-interface.md): there is no WebSocket client, folder-picker hook or tray.

## Context

Web and desktop need one frontend and one server. Desktop needs native folder selection and tray behavior.

## Decision

Embed Vite assets in orq-server with rust-embed. Tauri creates an external webview at the server's 127.0.0.1 origin after bind. Use the same HTTP and WS client and inject a Rust folder-picker hook. Build Vite before Cargo. Omit frontendDist and devUrl.

## Consequences

One origin carries the security policy. The compiled UI uses no Tauri IPC. Hold one server per data root with an independent lifetime lock. The tray only shows the window and quits. Validate Tauri build, navigation blocking and WebView2 smoke against the actual Windows build.
