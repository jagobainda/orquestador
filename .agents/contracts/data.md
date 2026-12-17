# Data contract

## Paths and coordination

Resolve an absolute, non-empty `ORQ_DATA_DIR` first, then the platform local data directory plus `OrquestadorDesktop` (Windows `%LOCALAPPDATA%\OrquestadorDesktop`). The standalone CLI and server use the same resolver. Reject the legacy Windows data directory and aliases resolving into it as a new data root. `--config`, `--politica` and `--db` are per-command explicit overrides. `ORQUESTADOR_HISTORICO` is a migration source override.

| Path under the root | Purpose |
| --- | --- |
| `proveedores.json`, `politica.json` | Portable configuration, Spanish legacy keys, UTF-8. |
| `historico.sqlite3` | Portable engine history, schema 3. |
| `capacity.json` | Private quota observation cache for the UI, keyed by configured budget. Updated from successful or unknown snapshots of explicit `orq cuota` operations using the default configuration. Per-command `--capacidad` files retain their legacy behavior. |
| `capacity.lock` | Exclusive writer lock for `capacity.json`, held while `orq cuota` merges its observations into the cache. |
| `resources/`, `backups/`, `data.lock` | Materialized engine resources, pre-replacement backups and same-user coordination. |

Use the standard library's file locks. An independent `server.lock` is held exclusively for a server lifetime, to allow one backend per data root without holding the portable data lock. Browser tabs may share the same backend. Ordinary operations hold a shared root lock until portable reads or writes finish, with an exclusive root lock for configuration replacement and migration. Every shared acquisition and the provider toggle first check for a pending replacement intent. If one exists they take the exclusive lock, recover and retry ([ADR 0028](../decisions/0028-data-integrity-guards.md)). Commands take the shared lock, and may create `data.lock`, only when `--config`, `--politica` or `--db` uses the default root; `orq metricas` follows the same rule. A path uses the default root when it identifies one of the root's files after making it absolute, resolving existing links and ignoring letter case, so another spelling of the same file still counts. A worker holds neither the lock nor a history connection while waiting for the child. It opens the history briefly to read the assignment and to write its PID and closure, under the shared lock when it is the root history by the same path identity. It skips those writes and adds one stderr line when the assignment row no longer matches the one it read at start. SQLite serializes short write transactions. Overrides outside the default root are independent of default-root replacement. Binaries install to `%LOCALAPPDATA%\Programs\OrquestadorDesktop` and WebView2 uses the Tauri identifier `com.orquestador.desktop`, so neither overlaps the data root ([ADR 0004](../decisions/0004-local-data-root.md)).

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

Use bundled SQLite via `rusqlite` with `foreign_keys=ON`, `busy_timeout=30000`, WAL on first creation or writable upgrade, and short `IMMEDIATE` write transactions. A new database is initialized by a write. Absent history on a pure query yields empty/default data. A current schema query uses read access and skips migration; an old supported file in the application-owned root is migrated before use. Reject greater versions. A `--db` that resolves to the legacy Python history is foreign. That covers `ORQUESTADOR_HISTORICO` or any file under `%LOCALAPPDATA%\orquestador`, after resolving case, `\\?\`, `..` and links. Queries open it only with `mode=ro&immutable=1` and refuse an older schema or a non-empty `-wal`, except `orq metricas`, which opens no history in place, foreign or not. It copies the database and its present `-wal` into a temporary directory, denying writers during the copy on Windows only, and queries the copy. It exits 1 to retry when a `-journal` exists or a writer holds the source, and refuses an older schema without migrating ([ADR 0041](../decisions/0041-flow-metrics-and-release-cutoff.md)). Writes exit 2 ([ADR 0012](../decisions/0012-deliberate-python-differences.md)). Migration compares the schema shape of the staged history rather than the textual DDL: objects, columns with type, nullability, default and key position, foreign keys, and indexes with uniqueness, origin, partial flag and key columns. `CHECK` expressions and partial-index predicates are not compared ([ADR 0006](../decisions/0006-portable-zip-snapshots.md)). Keep assignment attempt allocation in the same transaction as insert. Automatic close writes outcome fields and merges `aviso`, `reset_cuota` and `tokens` (`entrada`, `salida`, `pensamiento`, `cache_leida`, `total`) into `metricas` ([launch meta](orq-cli.md#launch-meta)), while explicit close updates present fields and uses explicit null to clear nullable values; an explicit `metricas` replaces the whole object, and explicit `aviso`, `reset_cuota` (text of at most 300 characters without secrets) or `tokens` (non-empty object of allowed token keys with non-negative integer values) merge into it or, without `metricas`, into the stored object.

## Configuration v1

The exact field validation, required keys, enum values, ordering and diagnostic rules are in E2a-modulos §2 (P-031–P-036). Use the same validation for CLI, migration and toggles. Inject integration descriptors and supported quota sources from the registry. Provider and model array order is meaningful. Preserve allowed underscore notes and unrelated values on a toggle. Reject credential keys and recognizable secrets at write and migration boundaries.

- Provider root has `version_esquema: 1`, `presupuestos` keyed by budget ID and ordered `proveedores[]`.
- Provider has `id, nombre, habilitado, estado_verificacion, verificacion?, integraciones, orden_esfuerzos, concurrencia_max, timeouts_s, modelo_predeterminado, modelos`.
- Integration has `adaptador, tipo, ejecutable?, solo_desde?, escritura, solo_lectura, esfuerzo_por_invocacion?, escritura_comandos?, red?`.
- Model has `id, alias?, familia, version, gama, habilitado, esfuerzos, esfuerzo, esfuerzo_predeterminado?, presupuestos, roles?, hipotesis?, equivalente_claude?`. `equivalente_claude` is `fable`, `opus`, `sonnet` or `haiku`: the Claude tier the Claude Code plugin shows for a worker on that model. It is set by tier, not derived from `gama`, which does not tell the top tier apart.
- Budget has `proveedor, nombre?, fuente_cuota, medidor, reserva_cierre_pct, umbral_presion_pct, perfil?, max_en_vuelo?`. Match meter by `scope` or `limit_id`, or use an empty matcher for manual input.
- Policy root has `version_esquema: 1, taxonomia, modelos_prohibidos?, familias_confirmacion_lanzamiento?, reserva_libre_antes_reset_min?, reserva_orquestador_pct, cuota_caducidad_min, seleccion, exploracion, escalado`. Preserve the legacy nested policy and its validation. `modelos_prohibidos` contains `{patron,motivo}`. `familias_confirmacion_lanzamiento` is a list of non-empty strings matched against each model's `familia`, defaulting to `["claude-fable", "gpt-astra", "gemini-carbon"]` in the default seed and when absent from an older policy ([ADR 0045](../decisions/0045-launch-confirmation-families.md)). `reserva_libre_antes_reset_min` is a number ≥ 0, see [selection overrides](orq-cli.md#selection-overrides).

Toggle accepts an existing ID and a boolean. Enabling requires `estado_verificacion == "verificado"`. Validate the candidate pair before replacing the provider file. The API sends a strong ETag over current configuration bytes, including policy. The CLI captures the same revision when reading. Recheck under the exclusive lock immediately before replacing the file via a sibling temporary. A stale revision yields a conflict and fresh state on reload. Toggling changes only `habilitado` and future launches and selections.

Default configuration: the sanitized `crates/orq-engine/defaults/` files are installed atomically, without overwriting, only by the server on startup when the default data root has neither `proveedores.json` nor `politica.json`. Under the exclusive lock it records `defaults.pending` beside them, stages both files, publishes each without overwriting and removes the marker. A marker left by an interruption makes the next startup publish whichever default is still missing. `orq` never installs them implicitly; on a root without configuration it fails with code 1 and a Spanish hint to run `orq migrar --desde <skill>` or open the app. `orq migrar` imports the real configuration as described in Migration source.

## Replacement

There is no export or import ([ADR 0038](../decisions/0038-providers-only-interface.md)). `orq migrar` replaces `proveedores.json`, `politica.json` and `historico.sqlite3` with one primitive. Under the exclusive root lock it validates the staged files, saves a validated backup generation, stages replacements on the same volume, closes connections, records recovery intent, replaces files with atomic renames and records completion. On failure it rolls back from backup. After an interruption, the last complete generation is restored before another operation proceeds ([ADR 0006](../decisions/0006-portable-zip-snapshots.md#replacement-and-recovery)).

## Migration source

Configuration comes from `--desde <skill>`. Compare the two installed clones when both exist, using parsed JSON equality with object keys order-insensitive and array order preserved. Compare the selected source to any present clone. A content disagreement fails before installation with exit code 1 and names both paths ([CLI contract](orq-cli.md#exit-codes)). Ignore and report skill-local SQLite copies. History precedence is `--historico <file>`, then `ORQUESTADOR_HISTORICO`, then `%LOCALAPPDATA%\orquestador\historico.sqlite3`. Read the legacy source without creating SQLite sidecars there, following the [foreign SQLite rule](../general.md): require the source to be quiescent, take read handles that deny writers while copying the database and any WAL to staging, and open SQLite only on the staged copy. Fail visibly when the source cannot be safely snapshotted. With identical logical config/history return success without replacement. Existing differing data require `--sobrescribir` and a backup.
