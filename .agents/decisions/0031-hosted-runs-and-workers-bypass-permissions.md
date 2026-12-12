# Hosted runs and workers bypass permissions

Partly superseded by [ADR 0038](0038-providers-only-interface.md): there is no hosted session. The skill's `--sin-sandbox-autorizado` rule remains.

## Context

Hosted orchestration and its workers need to progress through tool calls without repeated approvals. The E2 live CLI probe confirmed that Claude's `-p` accepts `--permission-mode bypassPermissions` without extra flags, `AskUserQuestion` still arrives through stdio `can_use_tool`, and native subagents inherit the mode. The `permissions.disableBypassPermissionsMode` policy silently fell back to `default`, as reported by `system/init.permissionMode`. Read-only reviewers did not wait for approval and Kimi `-p` used automatic approval.

## Decision

Start the hosted Claude session with `--permission-mode bypassPermissions` and retain `--permission-prompt-tool stdio`. Inspect the effective mode at initialization and publish the host warning once if Claude falls back. Keep the broker for questions and permissions the CLI still requires. The skill passes `--sin-sandbox-autorizado` to every `orq comando` and `orq lanzar`, and to `orq seleccionar` only for implementation and integration. Read-only roles keep precedence at launch, so review and exploration are selected under the sandbox restrictions they will run with. Standalone CLI defaults stay the same.

## Consequences

Native questions remain answerable in the conversation. Claude policy and explicit permission rules can still produce permission cards. The app leaves provider settings untouched.
