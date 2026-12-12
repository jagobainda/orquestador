# Origin-bound session

Partly superseded by [ADR 0038](0038-providers-only-interface.md): WebSocket tickets no longer exist.

## Context

Cookies are not isolated by port (RFC 6265 §8.5). Any service on another `127.0.0.1` port that the browser visits receives the `orq_<port>` cookie of [ADR 0003](0003-loopback-authentication.md) and can replay it against the whole API from outside the browser.

## Decision

The launch exchange redirects to `/#session=<secret>` instead of setting a cookie. The fragment never reaches a server, and only a script on the exact origin `http://127.0.0.1:<port>` can read it. The frontend moves it to `sessionStorage`, which is isolated by origin including the port, and clears the URL. Every API request carries it in `X-Orq-Session`. Browsers cannot add headers to a WebSocket handshake, so the frontend exchanges the header for a random ticket that lives at most 30 seconds and that the server consumes before the upgrade. The ticket is not bound to a run because whoever can request it already holds the session.

The cookie is removed. With the API behind the header its only remaining effect would be to gate the embedded assets, which contain no secret and ship inside the binary, so assets are public. A failed launch exchange keeps the static relaunch page.

## Consequences

A new tab or window has no secret and must reopen the launch link, which is single-use; a reload of the same tab keeps working. The desktop window follows the same flow through its launch URL. The secret is readable by scripts on the app origin, which the strict CSP limits to the embedded bundle.
