# Data contract

## Paths and coordination

Resolve an absolute, non-empty `ORQ_DATA_DIR` first, then the platform local data directory plus `OrquestadorDesktop` (Windows `%LOCALAPPDATA%\OrquestadorDesktop`). The standalone CLI and server use the same resolver. Reject the legacy Windows data directory and aliases resolving into it as a new data root. `--config`, `--politica` and `--db` are per-command explicit overrides. `ORQUESTADOR_HISTORICO` is a migration source override.

| Path under the root | Purpose |
| --- | --- |
| `proveedores.json`, `politica.json` | Portable configuration, Spanish legacy keys, UTF-8. |
| `historico.sqlite3` | Portable engine history, schema 3. |
| `app.sqlite3` | Local recent projects, app runs, run tree and normalized timeline. Independent schema version 1. |
| `capacity.json` | Private quota observation cache for the UI, keyed by configured budget. Updated from successful or unknown snapshots of explicit `orq cuota` operations using the default configuration. Per-command `--capacidad` files retain their legacy behavior. |
| `runs/<runUuid>/` | Hosted scratchpad, the [hosted run handoff](#hosted-run-handoff) (`plan.json`, `workers/<launchUuid>.json`) and session-local artifacts. |
| `resources/`, `backups/`, `data.lock` | Materialized engine resources, pre-replacement backups and same-user coordination. |

Use the standard library's file locks. An independent `server.lock` is held exclusively for a server lifetime, to allow one backend per data root without holding the portable data lock. Browser tabs may share the same backend. Ordinary operations hold a shared root lock until portable reads or writes finish, with an exclusive root lock for configuration replacement, export snapshot, import and migration. Every shared acquisition and the provider toggle first check for a pending replacement intent. If one exists they take the exclusive lock, recover and retry ([ADR 0028](../decisions/0028-data-integrity-guards.md)). A worker holds neither the lock nor a history connection while waiting for the child. It opens the history briefly to read the assignment and to write its PID and closure, under the shared lock when it is the root history. It skips those writes and adds one stderr line when the assignment row no longer matches the one it read at start. SQLite serializes short write transactions. Overrides outside the default root are independent of default-root replacement. Binaries install to `%LOCALAPPDATA%\Programs\OrquestadorDesktop` and WebView2 uses the Tauri identifier `com.orquestador.desktop`, so neither overlaps the data root ([ADR 0004](../decisions/0004-local-data-root.md)).

## Legacy SQLite v3

The schema is the effective Python layout (E2a-modulos §1). SQLite TEXT fields that contain JSON must accept escaped and unescaped Unicode. The first five tables and two indexes are migration 1, the authorization table is migration 2, and the `pid` column is migration 3.

```sql
CREATE TABLE ejecuciones (
  id TEXT PRIMARY KEY,
  fecha TEXT NOT NULL,
  orquestador_proveedor TEXT NOT NULL,
  orquestador_modelo TEXT NOT NULL,
  orquestador_version TEXT,
  scratchpad TEXT,
  estado TEXT NOT NULL DEFAULT 'en_curso'
);
CREATE TABLE tareas (
  ejecucion_id TEXT NOT NULL REFERENCES ejecuciones(id),
  id TEXT NOT NULL,
  rol TEXT NOT NULL,
  categorias TEXT NOT NULL,
  subcategoria TEXT,
  complejidad INTEGER NOT NULL CHECK (complejidad BETWEEN 1 AND 5),
  criticidad TEXT NOT NULL,
  descripcion TEXT,
  PRIMARY KEY (ejecucion_id, id)
);
CREATE TABLE selecciones (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL,
  tarea_id TEXT NOT NULL,
  fecha TEXT NOT NULL,
  proveedor TEXT,
  modelo TEXT,
  accion TEXT,
  exploracion INTEGER NOT NULL DEFAULT 0,
  confianza TEXT,
  motivo TEXT,
  candidatos TEXT,
  FOREIGN KEY (ejecucion_id, tarea_id) REFERENCES tareas(ejecucion_id, id)
);
CREATE TABLE asignaciones (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL,
  tarea_id TEXT NOT NULL,
  intento INTEGER NOT NULL,
  seleccion_id INTEGER REFERENCES selecciones(id),
  proveedor TEXT NOT NULL,
  modelo TEXT NOT NULL,
  version_modelo TEXT,
  familia TEXT,
  esfuerzo TEXT,
  adaptador TEXT NOT NULL,
  exploracion INTEGER NOT NULL DEFAULT 0,
  escalado_desde INTEGER REFERENCES asignaciones(id),
  inicio TEXT NOT NULL,
  fin TEXT,
  duracion_s REAL,
  estado TEXT NOT NULL,
  causa_fallo TEXT,
  codigo_salida INTEGER,
  metricas TEXT,
  evidencias TEXT,
  FOREIGN KEY (ejecucion_id, tarea_id) REFERENCES tareas(ejecucion_id, id),
  UNIQUE (ejecucion_id, tarea_id, intento)
);
CREATE TABLE evaluaciones (
  id INTEGER PRIMARY KEY,
  asignacion_id INTEGER NOT NULL REFERENCES asignaciones(id),
  fecha TEXT NOT NULL,
  fuente TEXT NOT NULL,
  evaluador TEXT,
  confianza REAL NOT NULL CHECK (confianza BETWEEN 0 AND 1),
  resultado TEXT NOT NULL,
  calidad REAL CHECK (calidad BETWEEN 0 AND 1),
  cumplimiento_requisitos REAL CHECK (cumplimiento_requisitos BETWEEN 0 AND 1),
  cumplimiento_instrucciones REAL CHECK (cumplimiento_instrucciones BETWEEN 0 AND 1),
  pruebas_ok INTEGER,
  pruebas_fallidas INTEGER,
  iteraciones INTEGER NOT NULL DEFAULT 1,
  correcciones INTEGER NOT NULL DEFAULT 0,
  intervenciones_humanas INTEGER NOT NULL DEFAULT 0,
  notas TEXT,
  evidencias TEXT
);
CREATE INDEX ix_asig_modelo ON asignaciones(proveedor, modelo, version_modelo);
CREATE INDEX ix_eval_asig ON evaluaciones(asignacion_id);
CREATE TABLE IF NOT EXISTS autorizaciones_modelos (
  proveedor TEXT NOT NULL,
  modelo TEXT NOT NULL,
  version_modelo TEXT NOT NULL DEFAULT '',
  estado TEXT NOT NULL CHECK (estado IN ('autorizado', 'baneado')),
  fecha TEXT NOT NULL,
  motivo TEXT,
  PRIMARY KEY (proveedor, modelo, version_modelo)
);
ALTER TABLE asignaciones ADD COLUMN pid INTEGER;
```

Use bundled SQLite via `rusqlite` with `foreign_keys=ON`, `busy_timeout=30000`, WAL on first creation or writable upgrade, and short `IMMEDIATE` write transactions. A new database is initialized by a write. Absent history on a pure query yields empty/default data. A current schema query uses read access and skips migration; an old supported file in the application-owned root is migrated before use. Reject greater versions. A `--db` that resolves to the legacy Python history is foreign. That covers `ORQUESTADOR_HISTORICO` or any file under `%LOCALAPPDATA%\orquestador`, after resolving case, `\\?\`, `..` and links. Queries open it only with `mode=ro&immutable=1` and refuse an older schema or a non-empty `-wal`. Writes exit 2 ([ADR 0012](../decisions/0012-deliberate-python-differences.md)). Import compares the schema shape rather than the textual DDL: objects, columns with type, nullability, default and key position, foreign keys, and indexes with uniqueness, origin, partial flag and key columns. `CHECK` expressions and partial-index predicates are not compared ([ADR 0006](../decisions/0006-portable-zip-snapshots.md)). Keep assignment attempt allocation in the same transaction as insert. Automatic close writes outcome fields, while explicit close updates present fields and uses explicit null to clear nullable values.

App schema 1 stores the neutral projection types of `orq-core` (`Project`, `Run`, `Worker`, `RunEventFrame`). It has `projects(id TEXT PRIMARY KEY, path TEXT UNIQUE NOT NULL, last_opened_at TEXT NOT NULL)`, `runs(id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id), state TEXT NOT NULL, started_at TEXT NOT NULL, ended_at TEXT, host_session_id TEXT, resume_command TEXT, last_seq INTEGER NOT NULL DEFAULT 0)`, and `run_events(run_id TEXT NOT NULL REFERENCES runs(id), seq INTEGER NOT NULL, type TEXT NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(run_id, seq))`. The app stores the [wire events](http-ws-api.md) and reconstructs the tree from `worker.upserted`. Allocate a sequence, insert the event and update the run watermark in one transaction. Host control payloads, unredacted input, ephemeral session permissions and process handles stay in memory. Persist only bounded, redacted viewer payloads. Hosted app IDs are distinct from legacy execution IDs.

## Hosted run handoff

This private contract links the hosted orchestrator, `orq lanzar`, `orq validar-plan` and the viewer. See [ADR 0021](../decisions/0021-hosted-worker-handoff.md). Each hosted run has its own directory, host and viewer. The viewer reads handoff records for its own run. The [host](orchestrator-host.md#hosted-claude-in-v1) injects exactly these variables into the hosted child, and every `orq` process it starts inherits them:

| Variable | Value |
| --- | --- |
| `ORQ_DATA_DIR` | The server's resolved data root, so `orq` calls from the session use the same root. |
| `ORQ_APP_RUN_ID` | The app run UUID. |
| `ORQ_APP_RUN_DIR` | The absolute path of `<data root>\runs\<ORQ_APP_RUN_ID>`, created by the host before spawning. |

`orq` treats the context as present only when both run variables are set, the ID is a UUID and the directory canonicalizes to an existing, non-reparse `runs/<ORQ_APP_RUN_ID>` directory under its resolved data root. Otherwise it writes nothing extra and behaves exactly as without the variables. Handoff files are written through a sibling temporary file and an atomic rename. A handoff write failure never changes stdout or the exit code. It adds one bounded Spanish line to stderr. These are the only side-effect differences, recorded in [ADR 0012](../decisions/0012-deliberate-python-differences.md).

`orq validar-plan` writes `runs/<runUuid>/plan.json` only with a present context and an empty `errores` list, replacing the previous snapshot. It skips the write when the snapshot would exceed 1 MiB. Its stdout and exit code are unchanged. `fase` and `archivos` come from the validated plan's `tareas[]`:

```json
{"validatedAt":"2026-12-02T18:00:00Z","tasks":[{"id":"T1","phase":"pistas","files":["src/example.rs"]}]}
```

`orq lanzar` writes `runs/<runUuid>/workers/<launchUuid>.json` with a fresh UUID v4 per launch. It writes the record before spawn (`starting`), after spawn (`running` with `pid`) and at the terminal state. Field types and nullability:

```text
LaunchRecord = {launchId:uuid, assignmentId:int|null, taskId:string|null, provider:string, integration:string,
                model:string, effort:string|null, role:exploration|implementation|integration|review,
                selectionReason:string|null, cwd:string, pid:int|null, metaPath:string, stdoutPath:string,
                stderrPath:string, reportPath:string|null, sessionId:string|null,
                state:starting|running|completed|failed|timed_out|canceled, startedAt:timestamp,
                endedAt:timestamp|null, exitCode:int|null, report:string|null}
```

- `assignmentId` is `--asignacion`. With it, a read-only history query supplies `taskId` from `asignaciones.tarea_id` and `selectionReason` from the linked `selecciones.motivo`. Without it both are null.
- `role` maps `--rol` and `state` maps the legacy meta state with the [Worker mappings](http-ws-api.md#http-endpoints).
- `sessionId` is the adapter session ID when the final metadata confirms it.
- `metaPath` and `reportPath` are informational. The viewer tails only `stdoutPath` and `stderrPath`, and only when they are regular non-reparse files.
- `report` is set at the terminal state from the report `lanzar` already reconstructs. It is UTF-8 Markdown, lossily decoded, truncated at a character boundary to 64 KiB and redacted with the shared secret pattern, which replaces each match with `[redactado]`. The viewer never reads `reportPath`.

The viewer projects each record into a `Worker` whose `id` is `launch:<launchId>`. Native Claude subagents use `task:<task_id>` and the orchestrator uses `root`. `Worker.id` always equals the `agentId` of that worker's [normalized events](normalized-event.md). `phase` and `assignedFiles` come from the `plan.json` task whose `id` equals `taskId`, otherwise null and empty. `durationMs` derives from `startedAt` and `endedAt`.

A native subagent's `taskId` comes from the `description` of its `Agent` or `Task` call when it starts with `[<id>]` followed by a space or the end, where `<id>` matches `[A-Za-z0-9][A-Za-z0-9._:-]{0,127}`. Only the first 160 characters are inspected. When `plan.json` has a task with that exact `id`, the worker takes its `phase`, its `files` as `assignedFiles` and the role of its phase: `exploracion → exploration`, `pistas → implementation`, `integracion → integration`, `revision → review`. Another phase keeps the fallback role. Otherwise the role falls back to the `subagent_type` mapping (`Explore → exploration`, legacy Spanish roles as in the [Worker mappings](http-ws-api.md#http-endpoints)) and `phase` and `assignedFiles` stay null and empty. The viewer re-resolves native workers when `plan.json` changes, without touching their state, times or parent. See [ADR 0036](../decisions/0036-native-subagent-task-id.md).

## Configuration v1

The exact field validation, required keys, enum values, ordering and diagnostic rules are in E2a-modulos §2 (P-031–P-036). Use the same validation for CLI, import, migration and toggles. Inject integration descriptors and supported quota sources from the registry. Provider and model array order is meaningful. Preserve allowed underscore notes and unrelated values on a toggle. Reject credential keys and recognizable secrets at write and portability boundaries.

- Provider root has `version_esquema: 1`, `presupuestos` keyed by budget ID and ordered `proveedores[]`.
- Provider has `id, nombre, habilitado, estado_verificacion, verificacion?, integraciones, orden_esfuerzos, concurrencia_max, timeouts_s, modelo_predeterminado, modelos`.
- Integration has `adaptador, tipo, ejecutable?, solo_desde?, escritura, solo_lectura, esfuerzo_por_invocacion?, escritura_comandos?, red?`.
- Model has `id, alias?, familia, version, gama, habilitado, esfuerzos, esfuerzo, esfuerzo_predeterminado?, presupuestos, roles?, hipotesis?`.
- Budget has `proveedor, nombre?, fuente_cuota, medidor, reserva_cierre_pct, umbral_presion_pct, perfil?, max_en_vuelo?`. Match meter by `scope` or `limit_id`, or use an empty matcher for manual input.
- Policy root has `version_esquema: 1, taxonomia, modelos_prohibidos?, reserva_orquestador_pct, cuota_caducidad_min, seleccion, exploracion, escalado`. Preserve the legacy nested policy and its validation. `modelos_prohibidos` contains `{patron,motivo}`.

Toggle accepts an existing ID and a boolean. Enabling requires `estado_verificacion == "verificado"`. Validate the candidate pair before replacing the provider file. The API sends a strong ETag over current configuration bytes, including policy. The CLI captures the same revision when reading. Recheck under the exclusive lock immediately before replacing the file via a sibling temporary. A stale revision yields a conflict and fresh state on reload. Toggling changes only `habilitado` and future launches and selections.

The [orchestrator catalog](http-ws-api.md#http-endpoints) comes from effective configuration for the server's data root. It lists enabled models of the enabled `claude` provider in configured order, with the model ID as the display name, since configured models have no name field. The first entry supplies the default. A disabled provider or an empty enabled list yields an empty catalog and a null default. Hosted launches validate the exact model ID against this same catalog.

Default configuration: the sanitized `crates/orq-engine/defaults/` files are installed atomically, without overwriting, only by the server on startup when the default data root has neither `proveedores.json` nor `politica.json`. Under the exclusive lock it records `defaults.pending` beside them, stages both files, publishes each without overwriting and removes the marker. A marker left by an interruption makes the next startup publish whichever default is still missing. `orq` never installs them implicitly; on a root without configuration it fails with code 1 and a Spanish hint to run `orq migrar --desde <skill>` or open the app. `orq migrar` imports the real configuration as described in Migration source.

## Portable archive

The archive has exactly four regular entries at the ZIP root. Use deflate and allow stored entries on read.

```json
{"format_version":1,"app_version":"0.1.0","exported_at":"2026-12-02T18:00:00Z","sqlite_user_version":3}
```

That object is `manifest.json`. The other entries are `proveedores.json`, `politica.json` and `historico.sqlite3`. App activity, transcripts, credentials, operational logs, scratchpads, backup copies and WebView2 data stay local. Export only after validating both JSON documents and the database for known secret keys and patterns. Inspect the snapshot before writing the download and fail with a redacted diagnostic if unsafe material is detected. `VACUUM INTO` produces the compact SQLite snapshot while the lock protects the config/DB boundary. Never ship SQLite sidecars.

Import uses the exact names as keys to staged files, rejects traversal, duplicates, links, encrypted entries and unexpected names, enforces a 100 MiB compressed limit and 256 MiB decompressed total, and rejects schema drift or broken foreign keys. Validate content, manifest version and `user_version`, run integrity and foreign-key checks, and migrate a supported older schema in staging. Preview is bound to the exact staged bytes, authenticated browser session and base revision. The base revision is the configuration revision plus a digest of the logical content of `historico.sqlite3` read through SQLite, so committed WAL transactions count. Commit requires explicit confirmation, a current revision and a validated backup. Under the exclusive root lock, stage replacements on the same volume, close connections, record recovery intent, replace files with atomic renames, and record completion. On failure roll back from backup. After interruption restore the last complete generation before another operation proceeds. Apply the same replacement primitive to migration.

The server serializes import commits and run start reservations with the same import mutex. A commit returns `409 host_busy` while any hosted run is active in any project. See [ADR 0032](../decisions/0032-one-active-run-per-project.md).

## Migration source

Configuration comes from `--desde <skill>`. Compare the two installed clones when both exist, using parsed JSON equality with object keys order-insensitive and array order preserved. Compare the selected source to any present clone. A content disagreement fails before installation with exit code 1 and names both paths ([CLI contract](orq-cli.md#exit-codes)). Ignore and report skill-local SQLite copies. History precedence is `--historico <file>`, then `ORQUESTADOR_HISTORICO`, then `%LOCALAPPDATA%\orquestador\historico.sqlite3`. Read the legacy source without creating SQLite sidecars there, following the [foreign SQLite rule](../general.md): require the source to be quiescent, take read handles that deny writers while copying the database and any WAL to staging, and open SQLite only on the staged copy. Fail visibly when the source cannot be safely snapshotted. With identical logical config/history return success without replacement. Existing differing data require `--sobrescribir` and a backup.
