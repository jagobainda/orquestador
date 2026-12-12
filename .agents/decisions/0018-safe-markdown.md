# Safe markdown

Partly superseded by [ADR 0038](0038-providers-only-interface.md): Markdown is no longer rendered. The navigation lock, CSP and redaction remain.

## Context

Orchestrator and worker transcripts contain untrusted authored text and tool output.

## Decision

Use react-markdown and remark-gfm, ignore raw HTML, omit remote images and allow only validated HTTP(S) links opened safely. Render tool input/output, worker fallback and paths as escaped text. Deny Tauri navigation and new windows outside the app origin, so external links do not open from the desktop window, and apply the axum CSP. Redact common secret patterns before viewer persistence and diagnostic logging.

## Consequences

No raw vendor protocol frames reach React. Syntax stays readable without remote content. Adversarial fixture tests exercise navigation, script URLs and redaction.
