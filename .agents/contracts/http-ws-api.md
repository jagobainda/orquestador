# HTTP and WebSocket contract

Axum serves the UI and same-origin versioned API. JSON uses UTF-8 and camelCase. IDs are opaque, and UUIDs are validated where specified. Timestamps are UTC RFC 3339. Errors are `{"error":{"code":"revision_conflict","message":"La configuración ha cambiado."}}`. Messages are Spanish and exclude raw OS errors, command input and tokens.

## Server startup

`orq-server [--port <u16>]` serves the data root resolved by the [data contract](data.md#paths-and-coordination). An explicit `--port` takes precedence over `ORQ_PORT`. With neither set, bind `127.0.0.1:4317` and retry with port `0` only on `AddrInUse`. Port `0` requests an ephemeral port. An invalid value exits with code 2. An explicit port in use or any other bind failure exits with code 1 and a Spanish diagnostic on stderr.

A server checks `server.lock` before binding. If another server holds the lock for the same data root, exit with code 1 and write «Ya hay un servidor de Orquestador Desktop usando esta carpeta de datos. Para trabajar en varios proyectos a la vez, usa la instancia abierta.» to stderr. After binding, stdout receives exactly one LF-terminated line and is flushed. Nothing else is written to stdout:

```text
URL: http://127.0.0.1:<port>/auth?token=<token>
```

`<port>` is the actual bound port, also used to validate Host and Origin, and `<token>` is the one-time launch secret. Diagnostics use stderr and never contain the token. The desktop binary runs the same server in process on an ephemeral port, prints nothing and opens its webview at that link.

## Authentication

Bind only `127.0.0.1`. Accept the actual `Host: 127.0.0.1:<port>` only. If an Origin is present, require exact `http://127.0.0.1:<port>`. A valid Origin is mandatory for browser mutations and WebSocket upgrades. Missing Origin is allowed for authenticated safe reads and browser navigation. Reject duplicates and mismatches before dispatch. CORS is disabled.

`GET /auth?token=<one-time-secret>` validates the startup token and exchanges it for a distinct, random session secret. It responds `303 Location: /#session=<secret>` with no cookie. This is the only browser bootstrap. Each launch link is single-use. A failed or repeated exchange returns `401` with a static `text/html; charset=utf-8` page without scripts that says `Abre de nuevo el enlace de arranque.` The frontend moves the secret from the fragment to `sessionStorage`, which only the exact origin `http://127.0.0.1:<port>` can read, and removes the fragment with `history.replaceState`. A reload of the same tab keeps the secret. A new tab has none and shows that the launch link must be opened again. The secret expires with the server. Keep the launch token and the secret out of diagnostics and capture. The browser uses relative URLs. See [ADR 0030](../decisions/0030-origin-bound-session.md).

Every `/api/*` HTTP request requires `X-Orq-Session: <secret>`, exactly once. `POST /api/v1/ws-tickets` returns 200 `{ticket:string}`, a random single-use ticket valid for 30 seconds. A WebSocket upgrade authenticates only with `ticket=<ticket>` in its query, which the server consumes before the upgrade; the session header and cookies do not authenticate an upgrade. Without valid credentials `/api/*` returns `401 authentication_required` JSON and the WS upgrade is refused with 401. Embedded UI assets carry no secret and are served without credentials. Every response carries:

```text
Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' ws://127.0.0.1:<port>; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'
X-Content-Type-Options: nosniff
Referrer-Policy: no-referrer
```

`/auth`, the 401 page and every `/api/*` response also carry `Cache-Control: no-store`.

## HTTP endpoints

All routes below begin `/api/v1`. An empty response has status 204. List ordering is explicit. Project IDs, run IDs and message IDs are UUIDs. Optional payload values are omitted or null as indicated. State-changing endpoints require body content type `application/json` when they have a JSON body. Reject unknown keys on mutations. Receive plain uploaded ZIP bytes on the preview route.

| Method and path | Request | Success |
| --- | --- | --- |
| GET `/capabilities` | — | 200 `{nativeFolderPicker:boolean}`. |
| GET `/active-runs` | — | 200 `{activeRuns:ActiveRun[]}` in reservation order, which is ascending `startedAt`. The array is empty when there are no active runs. |
| GET `/projects` | — | 200 `{projects:Project[]}`, most recent first. |
| POST `/projects` | `{path:string}` | 200 `{project:Project}`, reopen or record canonical existing local directory. |
| POST `/projects/pick` | Empty | 200 `{project:Project|null}`. Null means cancel. 404 when native picker unavailable. |
| GET `/projects/{projectId}/runs` | — | 200 `{runs:Run[]}`, newest first. |
| POST `/runs` | `{projectId:uuid,prompt:string,model:string}` | 201 `{run:Run}`, initial start record. 400 `invalid_model` when the model is unavailable. 409 `project_busy` when that project already has an active run. |
| GET `/runs/{runId}` | — | 200 `{run:Run,workers:Worker[],interactions:Interaction[],cursor:uint}`. Snapshot and watermark are from one read transaction with the host's synchronized pending state. |
| GET `/runs/{runId}/events?after=0&limit=200` | Sequence cursor and page size 1–500 | 200 `{events:Frame[],next:uint,hasMore:boolean}` in ascending sequence. `next` is the `after` of the following page: the last returned sequence, or `after` for an empty page. |
| POST `/runs/{runId}/messages` | `{messageId:uuid,text:string}` | 202 `{messageId}`, accepted into the root host queue. An identical retry with the same ID returns 202 again. The same ID with different text returns 409 `message_conflict`. An inactive or still `starting` run returns 409 `run_inactive`. A full host queue returns 500 `internal_error`. |
| POST `/runs/{runId}/stop` | `{confirmed:true}` | 202 `{state:"stopping"}`. Repeated calls during stopping return the same state. A paused run stops like a running one. An ended run returns 409 `run_inactive`. |
| POST `/runs/{runId}/pause` | Empty | 202 `{state:"paused"}` from `running`, `idle` or `awaiting_input`. A repeated call while paused returns the same state. A `starting`, `stopping` or ended run returns 409 `run_inactive`. |
| POST `/runs/{runId}/resume` | Empty | 202 `{state}` from `paused`, with the host's current turn state: `awaiting_input` while a subagent interaction opened during the pause is still pending, otherwise `running`. A `running`, `idle` or `awaiting_input` run returns 409 `run_not_paused`. A `starting`, `stopping` or ended run returns 409 `run_inactive`. |
| POST `/runs/{runId}/interactions/{interactionId}/answer` | `Answer` in the [interaction contract](questions-permissions.md) | 204 when accepted. A duplicate, stale or closed interaction returns 409 `interaction_stale`. An inactive or still `starting` run returns 409 `run_inactive`. |
| GET `/orchestrator-models` | — | 200 `{models:OrchestratorModel[],defaultModel:string\|null}`. Models are in configured order. `defaultModel` is the first model ID or null for an empty list. |
| GET `/providers` | — | 200 `{providers:Provider[]}` with strong `ETag`. Configured order. Reads cached observations only. |
| PATCH `/providers/{providerId}` | `If-Match: <etag>`, `{enabled:boolean}` | 200 `{provider:Provider}` with new `ETag`. A stale revision returns 409 `revision_conflict`. |
| GET `/stats` | Optional `provider`, `model`, `category` | 200 `{rows:Stat[]}`, the P-174 rows in the same order. |
| GET `/data/export` | — | 200 `application/zip` attachment, no-store. |
| POST `/data/import/preview` | `Content-Type: application/zip`, ZIP bytes | 200 `{importId:uuid,willReplace:boolean,sqliteUserVersion:uint}`; preview expires in 10 minutes. |
| POST `/data/import/{importId}/commit` | `{confirmed:true}` | 204 after backup and replacement. An expired preview or changed base revision returns 409 `import_stale`. Any active run returns 409 `host_busy` with «Hay ejecuciones activas. Espera a que terminen para importar.» The commit and every run start reservation exclude each other. |

`POST /runs` requires `model` to match the exact ID of a model in the [effective orchestrator catalog](data.md#configuration-v1). Validate it before reserving a project or creating a run or process. An unavailable ID returns `400 {"error":{"code":"invalid_model","message":"El modelo «<id>» no está habilitado para el orquestador."}}`. If the project is already active, return 409 `project_busy` with «Este proyecto ya tiene un orquestador activo. Detenlo o espera a que termine.» Runs in other projects may proceed concurrently.

A server-owned task reserves, starts and supervises each run, so a canceled request never leaves an unsupervised run. Startup failures after creation become run status events. Run-scoped endpoints and WebSocket subscriptions stay bound to the supplied `runId`. On shutdown the server stops all active runs and waits for every driver.

`Project`, `Run`, `Worker`, `RunEventFrame` (`Frame` below) and their state and role enums are neutral projection types in `orq-core`, serialized with serde in camelCase. `orq-engine::store::app` and `orq-server` both use them. `ActiveRun`, `OrchestratorModel`, `Provider` and `Stat` describe server responses.

```text
Project = {id, path:string, lastOpenedAt:timestamp}
Run = {id, projectId, state:RunState, startedAt:timestamp, endedAt:timestamp|null,
       hostSessionId:string|null, resumeCommand:string|null}
RunState = starting|running|idle|awaiting_input|paused|stopping|completed|failed|canceled|interrupted
ActiveRun = {runId:uuid, projectId:uuid, state:RunState, pendingInteractions:uint}
OrchestratorModel = {id:string, name:string}
Worker = {id:string, parentId:string|null, phase:string|null, role:WorkerRole|null, provider:string, model:string|null,
          effort:string|null, selectionReason:string|null, state:WorkerState, startedAt:timestamp|null,
          durationMs:uint|null, exitCode:int|null, assignedFiles:string[], report:string|null}
WorkerRole = orchestrator|exploration|implementation|integration|review
WorkerState = starting|running|completed|failed|timed_out|canceled|unknown
Provider = {id,name,color,icon,enabled:boolean,verification:string,canEnable:boolean,disabledReason:string|null,
            quotas:[{budgetId:string,remainingPct:number|null,blocked:boolean,observedAt:timestamp|null,source:string|null}]}
Stat = {provider:string, model:string, version:string|null, category:string, tasks:uint, nEff:number, mean:number,
        lcb:number, reliability:number|null, medianDurationS:number|null, medianQuota:Record<string,number>,
        averageComplexity:number|null, contradictions:uint, sources:string[], operationalFailures:uint}
```

- The `root` worker stays `running` while the run is `idle`, `awaiting_input` or `paused`; `Run.state` carries the turn status.
- `paused` is active, has no `endedAt` and keeps the project reservation, so it counts for `project_busy`, `host_busy`, `GET /active-runs`, shutdown and the desktop window rules. While paused, host turn changes do not change `Run.state`; only resume, stop or a terminal exit leave `paused`. Pausing withdraws pending interactions. Subagents may open new ones while paused; they stay pending until resume. `POST /runs/{runId}/messages` and interaction answers return 409 `run_paused` with «El orquestador está en pausa. Reanúdalo para continuar.» A server restart turns a paused run into `interrupted`, like any other active run. See [ADR 0035](../decisions/0035-hosted-run-pause.md).
- `Worker.id` equals the `agentId` of the worker's normalized events: `root`, `task:<task_id>` or `launch:<launchId>` ([hosted run handoff](data.md#hosted-run-handoff)). The root worker has role `orchestrator`. Legacy Spanish roles map `exploracion → exploration`, `implementacion → implementation`, `integracion → integration`, `revision → review`, and other values to null. Legacy states map `en_curso`/`lanzado → running`, `terminado → completed`, `fallido → failed`, `timeout → timed_out`, `cancelado → canceled`, and anything else to `unknown`.
- `OrchestratorModel.name` equals `id` today, because the configuration schema has no model display name. The catalog is empty when `claude` is disabled or has no enabled models.
- `Provider.quotas` lists every budget configured for the provider in configured order. A budget without an observation has `remainingPct:null, blocked:false, observedAt:null, source:null`. The list is empty only when the provider has no budgets.
- `Stat` maps P-174 one to one: `proveedor → provider`, `modelo → model`, `version`, `categoria → category`, `tareas → tasks`, `n_eff → nEff`, `media → mean`, `lcb`, `fiabilidad → reliability`, `duracion_mediana_s → medianDurationS`, `cuota_mediana → medianQuota`, `complejidad_media → averageComplexity`, `contradicciones → contradictions`, `fuentes → sources`, `fallos_operativos → operationalFailures`. Operational-only rows use the values fixed in [ADR 0012](../decisions/0012-deliberate-python-differences.md) (P-191).

Open project paths are absolute and canonicalized from an existing directory on a local drive letter. Reject UNC paths (`\\server\share`, `\\?\UNC\…`), device paths (`\\.\…` and `\\?\` without a drive letter), alternate streams and reparses that resolve to any of those. Allow the `\\?\C:\` drive prefix produced internally by canonicalization of a verified local path. Revalidate stored project and source roots at use. There are no arbitrary-file read endpoints. An imported archive cannot control a filesystem target. Bound prompt/message body, response and live queues. Use 1 MiB for text mutations unless the archive route explicitly provides its own cap.

Errors use `400 invalid_request` for malformed bodies, `400 invalid_model`, `401 authentication_required`, `403 forbidden_origin`, `404 not_found`, `409 revision_conflict|run_inactive|run_paused|run_not_paused|interaction_stale|import_stale|host_busy|project_busy|message_conflict` as listed per endpoint, `413 body_too_large`, `421 invalid_host`, `422 invalid_path|invalid_data|provider_unverified`, `428 revision_required`, and `500 internal_error` with a safe message. Refetch the provider list on a revision conflict. The UI displays the scope of a toggle when `GET /active-runs` reports any active runs. The server rejects worker-addressed messages, permissions and cancellation.

## WebSocket

`GET /api/v1/runs/{runId}/ws?after=<lastAppliedSequence>&ticket=<ticket>` upgrades with Host, Origin and a fresh ticket validated. Each connection and reconnection requests its own ticket. The run and cursor are validated before the upgrade: an unknown run returns 404 and a cursor that is not an unsigned integer or exceeds the run watermark returns 400 `invalid_request`. Frames are server-to-client JSON, with this tagged shape:

```json
{"seq":18,"type":"worker.upserted","data":{"id":"launch:33333333-3333-4333-8333-333333333333","parentId":"root","phase":"pistas","role":"implementation","provider":"example","model":"model-1","effort":"high","selectionReason":"Calidad demostrada","state":"running","startedAt":"2026-12-02T18:00:00Z","durationMs":null,"exitCode":null,"assignedFiles":["src/example.rs"],"report":null}}
```

```text
Frame = {seq:uint, type:"worker.upserted", data:Worker}
      | {seq:uint, type:"transcript.upserted", data:Event}
      | {seq:uint, type:"run.updated", data:Run}
      | {seq:uint, type:"interaction.opened", data:Interaction | InteractionRef}
      | {seq:uint, type:"interaction.closed", data:{id:uuid, outcome:"answered"|"withdrawn"|"expired"}}
InteractionRef = {id:uuid, kind:"question"|"permission"}
```

`Event` is the [normalized event](normalized-event.md) and `Interaction` is defined in the [interaction contract](questions-permissions.md). Interaction open/close sequences are durable. The stored and replayed `interaction.opened` frame carries only `InteractionRef`. The live frame carries the full `Interaction`. Snapshots expose only interactions still pending. On a replayed or redacted open frame refetch the run snapshot for content. Replay from storage then continue at the live watermark using a subscribe-before-replay handoff. The terminal `run.updated` is the last frame of a run: the server first drains the host observations and makes one final bounded read of worker records and logs. Every frame is persisted and replayed, so sequences are contiguous per run. Duplicate frames can be ignored by sequence. A gap causes replay from the last applied sequence, and a reconnect with an invalid cursor forces the client to reload the snapshot and timeline. Slow subscribers may be disconnected and replay. Use protocol ping/pong for liveness. After authentication loss, the UI shows that the launch link must be opened again.

On initial open, use run snapshot plus events through its watermark to hydrate transcript, then connect after that watermark. Keep the snapshot's authoritative pending set while hydrating older events. On WS loss retain view state and retry with capped backoff. Historical runs are read-only and can use snapshot plus paged replay.

Example mutation:

```text
PATCH /api/v1/providers/example
If-Match: "27ce"
Content-Type: application/json

{"enabled":false}
```
