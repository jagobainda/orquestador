# Data contract

## Paths and coordination

Resolve an absolute, non-empty `ORQ_DATA_DIR` first, then the platform local data directory plus `OrquestadorDesktop` (Windows `%LOCALAPPDATA%\OrquestadorDesktop`). The standalone CLI and server use the same resolver. `--config`, `--politica` and `--db` are per-command explicit overrides.

| Path under the root | Purpose |
| --- | --- |
| `proveedores.json`, `politica.json` | Portable configuration, Spanish keys, UTF-8. |
| `historico.sqlite3` | Portable engine history, schema 5. |
| `capacity.json` | Private quota observation cache for the UI, keyed by configured budget. Updated from successful or unknown snapshots of explicit `orq cuota` operations using the default configuration. Per-command `--capacidad` files keep their own schema and are written with LF. |
| `capacity.lock` | Exclusive writer lock for `capacity.json`, held while `orq cuota` merges its observations into the cache. |
| `resources/`, `backups/`, `data.lock` | Materialized engine resources, pre-replacement backups and same-user coordination. |

Use the standard library's file locks. An independent `server.lock` is held exclusively for a server lifetime, to allow one backend per data root without holding the portable data lock. Browser tabs may share the same backend. Ordinary operations hold a shared root lock until portable reads or writes finish, with an exclusive root lock for configuration replacement, default installation and recovery. Every shared acquisition and the provider toggle first check for a pending replacement intent. If one exists they take the exclusive lock, recover and retry ([ADR 0028](../decisions/0028-data-integrity-guards.md)). Commands take the shared lock, and may create `data.lock`, only when `--config`, `--politica` or `--db` uses the default root; `orq metricas` and `orq progreso` follow the same rule. The [night mode](orq-cli.md#night-mode) checks and `registrar ejecucion` with `autorizaciones` also read `proveedores.json` and `politica.json` of the default root, separately, under the shared lock that the command already holds or, when it holds none and the root folder exists, under one taken only for that read. A path uses the default root when it identifies one of the root's files after making it absolute, resolving existing links and ignoring letter case, so another spelling of the same file still counts. A worker holds neither the lock nor a history connection while waiting for the child. It opens the history briefly to read the assignment and to write its PID and closure, under the shared lock when it is the root history by the same path identity. It skips those writes and adds one stderr line when the assignment row no longer matches the one it read at start. `orq despierto` releases the lock after loading the configuration and opens the history briefly, in the same way, at each poll of the execution state. `orq esperar` reads neither configuration nor history and takes no lock. SQLite serializes short write transactions. Overrides outside the default root are independent of default-root replacement. Binaries install to `%LOCALAPPDATA%\Programs\OrquestadorDesktop` and WebView2 uses the Tauri identifier `com.orquestador.desktop`, so neither overlaps the data root ([ADR 0004](../decisions/0004-local-data-root.md)).

## History SQLite v5

History uses a versioned SQLite schema (`PRAGMA user_version = 5`). SQLite TEXT fields that contain JSON are written with compact `serde_json` UTF-8 and readers accept both escaped and unescaped Unicode. The first five tables and two indexes are migration 1 (`SCHEMA_V1`), the authorization table is migration 2 (`SCHEMA_V2`), the `pid` column is migration 3 (`SCHEMA_V3`), the execution `modo` column is migration 4 (`SCHEMA_V4`), which leaves every existing execution `normal` ([ADR 0052](../decisions/0052-scheduled-start-and-night-mode.md)), and the `autorizaciones_ejecucion` table with the assignment `autorizacion_id` column is migration 5 (`SCHEMA_V5`), which adds no row and leaves every existing assignment without authorization ([ADR 0054](../decisions/0054-registered-launch-authorizations.md)).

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
ALTER TABLE ejecuciones ADD COLUMN modo TEXT NOT NULL DEFAULT 'normal' CHECK (modo IN ('normal', 'noche'));
CREATE TABLE IF NOT EXISTS autorizaciones_ejecucion (
  id INTEGER PRIMARY KEY,
  ejecucion_id TEXT NOT NULL REFERENCES ejecuciones(id),
  familia TEXT NOT NULL,
  tareas TEXT,
  max_lanzamientos INTEGER CHECK (max_lanzamientos IS NULL OR max_lanzamientos >= 1),
  fecha TEXT NOT NULL,
  UNIQUE (ejecucion_id, familia)
);
ALTER TABLE asignaciones ADD COLUMN autorizacion_id INTEGER REFERENCES autorizaciones_ejecucion(id);
```

Use bundled SQLite via `rusqlite` with `foreign_keys=ON`, `busy_timeout=30000`, WAL on first creation or writable upgrade, and short `IMMEDIATE` write transactions. A new database is initialized by a write. Absent history on a pure query yields empty/default data. A current schema query uses read access and skips migration; an older supported schema is migrated in place before use, except `orq metricas` and `orq progreso`, which open no history in place, and a pure query of a v4 history that SQLite opens read-only (`sqlite3_db_readonly`, whether from the file attribute, its ACL or its folder), which reads it as it is; an older read-only history still needs its migration and fails. Every history a command reads has reached `user_version` 4, so the execution mode reader requires the `modo` column. The authorization readers and `historial` do not require migration 5 and read a v4 history as one without authorizations. A stored `modo` other than `normal` or `noche`, which only bypassing the `CHECK` can produce, is never interpreted: the command exits 2 with `error: la ejecución <ID> tiene un modo no válido en el histórico: <valor>`. `orq metricas` and `orq progreso` copy the database and its present `-wal` into a temporary directory, denying writers during the copy on Windows only, and query the copy; they exit 1 to retry when a `-journal` exists or a writer holds the source, and refuse an older schema without migrating ([ADR 0041](../decisions/0041-flow-metrics-and-release-cutoff.md), [ADR 0053](../decisions/0053-pause-and-progress.md)). Reject schema versions greater than 5. Every `--db` override opens like the default history and takes `data.lock` when it resolves to the default root ([ADR 0051](../decisions/0051-retire-python-prototype.md)). Recording an execution accepts `modo` `normal` or `noche`, absent or `null` meaning `normal`; an existing execution keeps its row, and an explicit `modo` that differs from the stored one exits 2 without writing. Its optional `autorizaciones` are inserted with the new execution in the same transaction, one row per family with `tareas` as the compact JSON of the sorted task list or `NULL`; for an existing execution, absent `autorizaciones` keep the stored ones, and a list that differs from them in any family, task set or limit, an empty list against stored rows included, exits 2 without writing ([registered authorizations](orq-cli.md#registered-authorizations)). Recording an assignment reads the execution mode, the model states and the execution's authorizations and computes `autorizacion_id` inside its write transaction, counting the assignments that already carry each authorization, so concurrent writers can never exceed `max_lanzamientos` nor slip past a night execution recorded meanwhile; an `autorizacion_id` in the data is ignored. In a night execution, `lanzar --asignacion` reserves the assignment in one write transaction, storing the PID of `orq` only when the row is `lanzado` without `pid`, so two launches cannot share it. Keep assignment attempt allocation in the same transaction as insert. Automatic close writes outcome fields and merges `aviso`, `reset_cuota` and `tokens` (`entrada`, `salida`, `pensamiento`, `cache_leida`, `total`) into `metricas` ([launch meta](orq-cli.md#launch-meta)), while explicit close updates present fields and uses explicit null to clear nullable values; an explicit `metricas` replaces the whole object, and explicit `aviso`, `reset_cuota` (text of at most 300 characters without secrets) or `tokens` (non-empty object of allowed token keys with non-negative integer values) merge into it or, without `metricas`, into the stored object. Recording an assignment requires `version_modelo` to be a string or `null`, so the ban check and the insert use the same value; an empty string is stored as `""` and, like `null`, matches only the bans without a version. It also requires `exploracion` to be a boolean or `null` (absent or `null` is `false`); closing requires `metricas.cuota` to be a list or `null` and every `metricas.cuota[].observado` to be a boolean or `null`. Any other type is rejected with exit 2 before writing, so stored rows stay readable by the strict readers.

## Configuration v1

Use the same pure validation in `orq-core` for the CLI and provider toggles. Inject integration descriptors and supported quota sources from the registry. `version_esquema` must be the integer `1`; boolean flags require booleans (absent or `null` counts as `false` only on optional task, plan, capacity and stored observation flags, while policy flags must be booleans). Provider and model array order is meaningful. Preserve allowed underscore notes, existing line endings and unrelated values on a toggle. Reject credential keys and recognizable secrets at write boundaries.

- Provider root has `version_esquema: 1`, `presupuestos` keyed by budget ID and ordered `proveedores[]`.
- Provider has `id, nombre, habilitado, estado_verificacion, verificacion?, integraciones, orden_esfuerzos, concurrencia_max, timeouts_s, modelo_predeterminado, modelos`.
- Integration has `adaptador, tipo, ejecutable?, solo_desde?, escritura, solo_lectura, esfuerzo_por_invocacion?, escritura_comandos?, red?`.
- Model has `id, alias?, familia, version, gama, habilitado, esfuerzos, esfuerzo, esfuerzo_predeterminado?, presupuestos, roles?, hipotesis?, equivalente_claude?`. `equivalente_claude` is `fable`, `opus`, `sonnet` or `haiku`: the Claude tier the Claude Code plugin shows for a worker on that model. It is set by tier, not derived from `gama`, which does not tell the top tier apart.
- Budget has `proveedor, nombre?, fuente_cuota, medidor, reserva_cierre_pct, umbral_presion_pct, perfil?, max_en_vuelo?`. Match meter by `scope` or `limit_id`, or use an empty matcher for manual input.
- Policy root has `version_esquema: 1, taxonomia, modelos_prohibidos?, familias_confirmacion_lanzamiento?, reserva_libre_antes_reset_min?, reserva_orquestador_pct, cuota_caducidad_min, seleccion, exploracion, escalado`. Policy validation checks every nested section (`seleccion`, `exploracion`, `escalado`), requiring explicit lists and booleans where specified; a present `escalado.causas.<causa>.penaliza`, `exploracion.habilitada`, `exploracion.requiere_verificable` or `exploracion.requiere_reversible` that is not a boolean, `null` included, is reported as `<ruta>: tipo no válido (<tipo>)`. `modelos_prohibidos` contains `{patron,motivo}`. `familias_confirmacion_lanzamiento` is a list of non-empty strings matched against each model's `familia`, defaulting to `["claude-fable", "gpt-astra", "gemini-carbon"]` in the default seed and when absent from an older policy ([ADR 0045](../decisions/0045-launch-confirmation-families.md)). `reserva_libre_antes_reset_min` is a number ≥ 0, see [selection overrides](orq-cli.md#selection-overrides).

Toggle accepts an existing ID and a boolean. Enabling requires `estado_verificacion == "verificado"`. Validate the candidate pair before replacing the provider file. The API sends a strong ETag over current configuration bytes, including policy. The CLI captures the same revision when reading. Recheck under the exclusive lock immediately before replacing the file via a sibling temporary. A stale revision yields a conflict and fresh state on reload. Toggling changes only `habilitado` and future launches and selections.

Default configuration: the sanitized `crates/orq-engine/defaults/` files are installed atomically, without overwriting, only by the server on startup when the default data root has neither `proveedores.json` nor `politica.json`. Under the exclusive lock it records `defaults.pending` beside them, stages both files, publishes each without overwriting and removes the marker. A marker left by an interruption makes the next startup publish whichever default is still missing. `orq` never installs them implicitly; on a root without configuration it fails with code 1 and `error: no hay configuración en <raíz>; abre Orquestador Desktop para instalar la configuración inicial o copia ahí proveedores.json y politica.json`. When only one of the two files is missing, the server does not complete it and `orq` fails with code 1 and `error: falta <archivo> en <raíz>; restáuralo o cópialo de otra instalación`.

## Replacement

There is no export, import or migration command ([ADR 0038](../decisions/0038-providers-only-interface.md), [ADR 0051](../decisions/0051-retire-python-prototype.md)). The engine keeps the atomic replacement and recovery primitive in `store/portable` to protect `proveedores.json`, `politica.json` and `historico.sqlite3` in the data root. Under the exclusive root lock, `portable::replace` recovers any prior intent, stages copies on the same volume, writes a backup generation under `backups/` with an integrity-checked SQLite snapshot and `backup.json`, writes `backups/replace.json`, removes SQLite sidecars, swaps the files with atomic persists and removes the intent file; on failure it restores from the backup. After an interruption, `portable::recover` restores the last complete generation before any command using the default root (`portable::lock_shared`), provider toggle or server startup proceeds ([ADR 0028](../decisions/0028-data-integrity-guards.md)).
