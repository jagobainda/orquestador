# Desktop smoke

## Context

Web Playwright covers interaction, but the bundled external WebView2 path needs direct evidence.

## Decision

Use Playwright CDP for desktop smoke with an isolated WebView2 profile, temporary ORQ_DATA_DIR and test-bound debugging endpoint. Verify the app page, authenticated connection and shutdown. An ordinary release has no configured debugging endpoint.

## Consequences

Phase 0 checks CDP compatibility. If WebView2 ignores supported debug flags, collect window and backend evidence separately and retain the desktop screenshot gate with native capture.
