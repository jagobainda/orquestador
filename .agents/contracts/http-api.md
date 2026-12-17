# HTTP contract

Axum serves the Providers page and a same-origin versioned API. There is no WebSocket. JSON uses UTF-8 and camelCase. Timestamps are UTC RFC 3339. Errors are `{"error":{"code":"revision_conflict","message":"La configuración ha cambiado."}}`. Messages are Spanish and exclude raw OS errors, command input and tokens. Every error message passes through the shared secret redaction, so a secret pattern, such as one in a configuration key named by a `422 invalid_data`, reaches the client as `[redactado]` with the same status and body structure.

## Server startup

`orq-server [--port <u16>]` serves the data root resolved by the [data contract](data.md#paths-and-coordination). An explicit `--port` takes precedence over `ORQ_PORT`. With neither set, bind `127.0.0.1:4317` and retry with port `0` only on `AddrInUse`. Port `0` requests an ephemeral port. An invalid value exits with code 2. An explicit port in use or any other bind failure exits with code 1 and a Spanish diagnostic on stderr.

A server checks `server.lock` before binding. If another server holds the lock for the same data root, exit with code 1 and write «Otra instancia de Orquestador Desktop ya usa esta carpeta de datos. Usa la instancia abierta.» to stderr. After binding, stdout receives exactly one LF-terminated line and is flushed. Nothing else is written to stdout:

```text
URL: http://127.0.0.1:<port>/auth?token=<token>
```

`<port>` is the actual bound port, also used to validate Host and Origin, and `<token>` is the one-time launch secret. Diagnostics use stderr and never contain the token. The desktop binary runs the same server in process on an ephemeral port, prints nothing and opens its webview at that link. Startup recovers an interrupted replacement and then installs the default configuration as the [data contract](data.md#configuration-v1) describes.

## Authentication

Bind only `127.0.0.1`. Accept the actual `Host: 127.0.0.1:<port>` only. If an Origin is present, require exact `http://127.0.0.1:<port>`. A valid Origin is mandatory for browser mutations. Missing Origin is allowed for authenticated safe reads and browser navigation. Reject duplicates and mismatches before dispatch. CORS is disabled.

`GET /auth?token=<one-time-secret>` validates the startup token and exchanges it for a distinct, random session secret. It responds `303 Location: /#session=<secret>` with no cookie. This is the only browser bootstrap. Each launch link is single-use. A failed or repeated exchange returns `401` with a static `text/html; charset=utf-8` page without scripts that says `Abre de nuevo el enlace de arranque.` The frontend moves the secret from the fragment to `sessionStorage`, which only the exact origin `http://127.0.0.1:<port>` can read, and removes the fragment with `history.replaceState`. A reload of the same tab keeps the secret. A new tab has none and shows that the launch link must be opened again. The secret expires with the server. Keep the launch token and the secret out of diagnostics and capture. The browser uses relative URLs. See [ADR 0030](../decisions/0030-origin-bound-session.md).

Every `/api/*` request requires `X-Orq-Session: <secret>`, exactly once. Without valid credentials `/api/*` returns `401 authentication_required` JSON. Embedded UI assets carry no secret and are served without credentials. Every response carries:

```text
Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
```

`/auth`, the 401 page and every `/api/*` response also carry `Cache-Control: no-store`.

## HTTP endpoints

All routes below begin `/api/v1`. The mutation requires body content type `application/json` and rejects unknown keys.

| Method and path | Request | Success |
| --- | --- | --- |
| GET `/providers` | — | 200 `{providers:Provider[]}` with strong `ETag`. Configured order. Reads cached observations only. |
| PATCH `/providers/{providerId}` | `If-Match: <etag>`, `{enabled:boolean}` | 200 `{provider:Provider}` with new `ETag`. A stale revision returns 409 `revision_conflict`. |

```text
Provider = {id,name,color,icon,enabled:boolean,verification:string,canEnable:boolean,disabledReason:string|null,
            quotas:[{budgetId:string,remainingPct:number|null,blocked:boolean,observedAt:timestamp|null,source:string|null}]}
```

- `Provider.quotas` lists every budget configured for the provider in configured order. A budget without an observation has `remainingPct:null, blocked:false, observedAt:null, source:null`. The list is empty only when the provider has no budgets.
- The toggle follows [ADR 0019](../decisions/0019-atomic-provider-toggle.md) and the [data contract](data.md#configuration-v1).

Errors use `400 invalid_request` for malformed bodies, `401 authentication_required`, `403 forbidden_origin`, `404 not_found`, `409 revision_conflict`, `413 body_too_large`, `421 invalid_host`, `422 invalid_data|provider_unverified`, `428 revision_required` and `500 internal_error` with a safe message. Refetch the provider list on a revision conflict. After authentication loss, the UI shows that the launch link must be opened again.

Example mutation:

```text
PATCH /api/v1/providers/example
If-Match: "27ce"
Content-Type: application/json

{"enabled":false}
```
