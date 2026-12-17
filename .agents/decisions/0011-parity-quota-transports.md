# Quota transports

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): preserving the Python budget identifiers and the parity scope no longer apply.

## Context

The widgets and Python sometimes use different transports or interpret absent meters differently. Selection depends on Python budget identifiers and statuses.

## Decision

Preserve P-054–079 and E2a-modulos §5. Claude uses -p /usage stream-json, Codex uses app-server account/rateLimits/read, Kimi uses its temporary loopback web process and /api/v1/oauth/usage, and Antigravity uses -p /usage in JSON. Catalogs remain Codex model/list, Kimi /api/v1/models and Antigravity models. Keep existing meter predicates, stale/unknown decisions and blocked signals. Keep Kimi bearer in memory and constrain the HTTP client to the declared local endpoint.

## Consequences

No application OAuth refresh or credential writes. Widget-only parser changes, including omitted Antigravity zero fields and additional Codex windows, stay outside parity. Fake fixtures reproduce errors, missing windows and transport sequencing. No automatic test makes a real quota request.
