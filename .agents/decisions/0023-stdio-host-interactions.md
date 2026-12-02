# Stdio host interactions

## Context

The host needs questions and approvals alongside the Claude conversation. E2d examined the Agent SDK control channel and an HTTP MCP fallback. The authorized `informes/H1-humo.md` smoke test passed all nine checks on Claude Code 2.1.334, including native questions, select/deny/allow, interruption, resume and a background child permission.

## Decision

Use `--permission-prompt-tool stdio` with the SDK-style `initialize` handshake. Native `AskUserQuestion` arrives as `can_use_tool` and ordinary permission requests use the same path. Correlate responses to outgoing requests by host-generated IDs and ignore echoed replies to CLI-originated requests. Accept recurring `system/init` and use session lifecycle signals to distinguish turn completion from idle. Keep a transport-independent UI contract. Remove every inherited `CLAUDE*` variable except `CLAUDE_CONFIG_DIR` and set the intended child flags explicitly, as the [host contract](../contracts/orchestrator-host.md#hosted-claude-in-v1) lists. Remembered permissions use only allow-rule suggestions rewritten to the session destination ([interaction contract](../contracts/questions-permissions.md#claude-stdio-mapping)).

## Consequences

The skill continues to use the native question tool. The app needs no MCP HTTP service, rmcp dependency or permanent permission writes. H1 did not exercise `control_cancel_request`, remembering permissions, queued interruption or a foreground-child permission. Verify these against synthetic protocol fixtures and capability checks. Treat 2.1.334 as the minimum supported host version and retain a regression case for the H1 echo and background-idle ordering.
