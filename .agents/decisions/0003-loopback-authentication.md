# Loopback authentication

Partly superseded by [ADR 0030](0030-origin-bound-session.md): the session cookie is replaced by an origin-bound session secret and single-use WebSocket tickets. Host, Origin, the launch token and the CSP below still apply.

Partly superseded by [ADR 0038](0038-providers-only-interface.md): WebSocket tickets and the `ws://` CSP source no longer exist.

## Context

Loopback alone does not distinguish an app client from a rebinding site or cross-site request.

## Decision

Use an IPv4 loopback listener, exact Host, validated Origin, a one-time launch token generated at startup and a separately generated HttpOnly SameSite=Strict cookie. Require Origin for browser writes and WS. Do not log any secret, including bootstrap URLs in routine logging. The standalone process prints its initial link to its local console only. Permit the same WS origin in CSP.

## Consequences

Session cookies include the port in their names and never expose credentials to JavaScript. A server restart invalidates them.
