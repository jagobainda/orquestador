# CLI contract

The authoritative oracle is the `.claude` clone of the skill and the Phase 2 matrix `informes/E2a-paridad.md` (P-001–P-205), complemented by `informes/E2a-modulos.md`. These reports are in the execution scratchpad. Freeze the same Spanish subcommands, flags, ordering and JSON keys. Document exceptions in [ADR 0012](../decisions/0012-deliberate-python-differences.md) and the associated ADRs. Phase 0 freezes this surface in the clap definitions.

`orq [--config PATH] [--politica PATH] [--db PATH] <command>`. Options precede the command. A `--db` naming the legacy Python history is read-only ([data contract](data.md#legacy-sqlite-v3)). Brackets indicate optional flags. Only `--add-dir`, `--brief` and `--excluir` repeat. JSON arguments accept an inline object starting with `{` after leading whitespace, a UTF-8 file or `-` for stdin. Help at each level and `orq --version` return 0 without loading data. Legacy commands validate configuration before dispatch. Migration validates its source instead. The provider toggle uses the same validation before commit.

| Command and arguments | Stdout and effects | Matrix |
| --- | --- | --- |
| `validar` | `{ok,proveedores,categorias}`. For an effort listed in `esfuerzos` but missing from `orden_esfuerzos`, the error names the effort and gives both configuration fixes. | P-031–036 |
| `comprobar [--orquestador P] [--capacidad PATH] [--catalogo]` | Map provider ID to integration availability, optional catalog and version notices. A successful catalog with discrepancies adds [`avisos_catalogo`](#catalog-and-quota-notices) after `catalogo`. When supplied, updates capacity. | P-037–048; catalog notices new |
| `capacidad --orquestador P/M --capacidad PATH` | Full capacity object. Sets orchestrator/model verification and retains unrelated fields. | P-049–053 |
| `cuota [--presupuesto B] [--restante NUM] [--fuente TEXT] [--hora ISO] [--proveedor P] [--capacidad PATH]` | `{lectura,presupuestos,avisos}`. Manual budget has precedence and requires remaining percentage. Automatic lookup uses the first integration that supports quota and reports [budgets with no matching meters](#catalog-and-quota-notices). An automatic lookup of a disabled provider exits 2 with `<id> está deshabilitado en proveedores.json: no se consulta su cuota` and runs no integration. Updates an explicit capacity file and the default-root UI observation cache when applicable. | P-054–079; disabled check and missing meter notices new |
| `modelos --proveedor P` | First supported catalog as a JSON list. | P-080–084 |
| `comando --proveedor P --modelo M --rol R --repo PATH [--orquestador P] [--scratch PATH] [--salida PATH] [--brief-ref PATH] [--add-dir PATH] [--solo-lectura] [--sin-sandbox-autorizado]` | CLI `{argv,entorno,stdin}` or native `{herramienta,model,effort?,nota}`. Shows the launch plan, with no spawn. Its only writes are the `data.lock` coordination file that the shared lock creates when a default data-root file is used, which parity recognizes, and the recovery of an interrupted replacement ([data contract](data.md#paths-and-coordination)). Engine resource paths name the location `lanzar` materializes ([ADR 0014](../decisions/0014-engine-provider-resources.md)). | P-085–104 |
| `lanzar` with all `comando` flags plus `--brief PATH\|- --meta PATH [--timeout SECONDS] [--asignacion N] [--progreso]` | Concatenates briefs in input order. `--brief -` reads one brief block from UTF-8 stdin and places it at its position among the briefs; at most one `-`. After reading the briefs and validating the integration, executable and argv, creates the missing parent folders of `--meta` and `--salida` and the `--scratch` folder before any other write; a launch rejected earlier creates nothing. Blocks through worker exit. Writes legacy meta, logs, adapter brief and report as applicable. Emits final [launch meta](#launch-meta) with outcome and optional assignment close. With `--progreso`, while the worker runs, stderr receives one [progress line](#launch-progress) per final assistant message and tool call. Stdout is unchanged. A stale cancellation marker is removed before the worker starts. | P-105–128; `-`, `--progreso`, folder creation and launch meta fields new |
| `cancelar --meta PATH` | Writes the legacy cancellation marker. `{solicitado:true,meta:PATH}`, also when no launch is running; the next `lanzar` with that meta removes the marker before it starts. A missing parent folder is a runtime failure. | P-129–131 |
| `seleccionar --tarea JSON [--capacidad PATH] [--ejecucion ID] [--autores P/M,P/M] [--excluir P/M,...] [--fallo P/M:CAUSE] [--forzar P/M --motivo TEXT] [--sin-exploracion] [--sin-sandbox-autorizado] [--registrar] [--detalle]` | `{tarea,accion,elegido,exploracion,confianza,requiere_autorizacion_usuario,autorizacion_pendiente,requiere_confirmacion_lanzamiento?,motivo,limitaciones,candidatos,explicacion,avisos?,seleccion_id?}`. Registration requires execution ID. No eligible model is a successful selection result. Task categories and subcategory are checked against the policy taxonomy with or without `--registrar`, with the same code 2 and message. For `rol: revision`, exclude a candidate that shares a model ID or configured family and version with any `--autores` reference. Set `excluido` to `mismo modelo que un autor de la tarea` when this rule excludes the candidate. `--excluir` matches exact references. See [reviewer model identity](../decisions/0048-reviewer-model-identity.md) and [selection overrides](#selection-overrides). | P-132–152; taxonomy check without registration, `--forzar`, launch confirmation and reviewer model exclusion new |
| `registrar TIPO --datos JSON` | `ejecucion → {ejecucion_id}`, `fin-ejecucion → {ok}`, `tarea → {ok}`, `asignacion → {asignacion_id}`, `cierre → {ok}`, `evaluacion → {evaluacion_id}`. Field/transaction rules in matrix. `registrar --help` lists, per type, the required and optional fields and their allowed values. `cierre` also accepts `tarea_id` and `proveedor` instead of `asignacion_id`, see [closing by task](#closing-by-task). | P-153–171; field help and closing by task new |
| `stats [--proveedor P] [--modelo M] [--categoria C] [--json]` | Table and explanatory line, or JSON array of evidence projected by provider/model/version/category. Full row in P-174. | P-172–176 |
| `historial [--ultimos N] [--json]` | Default 20. Table with orphan warnings or array with optional `proceso_vivo`. Full row in P-179. | P-177–180 |
| `metricas [--desde FECHA] [--hasta FECHA] [--ejecucion ID] [--json]` | Read-only flow metrics per execution and in total, see [flow metrics](#flow-metrics). Like every command, when `--config`, `--politica` or `--db` uses the default data root it first takes the shared root lock, which may create `data.lock` there, and completes a pending replacement recovery. | New |
| `validar-plan JSON` | `{errores,avisos}`; no history access. | P-181–183 |
| `modelo ACCION [--proveedor P] [--modelo M] [--motivo TEXT] [--capacidad PATH] [--criticidad CRIT] [--solo-version] [--json]` | `listar` and `pendientes` return table or row arrays as in P-185/186. `autorizar` and `banear` return `{proveedor,modelo,version,estado,fecha,motivo}`; `desbanear → {proveedor,modelo,desbaneados}`. `equivalente` requires `--proveedor` and `--modelo`, reads only the configuration and returns `{proveedor,modelo,equivalente_claude}` with the model's `equivalente_claude` or `null`; an unknown provider or model exits 2. | P-184–189; `equivalente` new |
| `proveedor activar ID`, `proveedor desactivar ID` | `{proveedor,habilitado,estado_verificacion}`. Updates only the enabled flag using the data contract. | New |
| `migrar --desde DIR [--historico PATH] [--sobrescribir]` | `{ok:true,cambiado,avisos}`. Sources, idempotency and backups in the data contract. Overrides `--config`, `--politica` and `--db` are incompatible with migration. | New |

`R` is one of `exploracion, implementacion, integracion, revision`. `CRIT` is `baja, media, alta, critica`, default `media`. Preserve the exact absence/null conventions, pretty JSON with order and UTF-8, numeric shapes and the legacy text tables per P-007–010 and P-027. Legacy timestamps are UTC ISO 8601 with `+00:00`, without fractions except where P-026 preserves them.

### Catalog and quota notices

`comprobar --catalogo` adds `avisos_catalogo` only for a provider with a successful catalog and at least one discrepancy. The entries have keys `{tipo,modelo,mensaje}`. They list `configurado_ausente` in configuration order, followed by `catalogo_sin_configurar` in catalog order. The comparison uses exact model IDs.

- `configurado_ausente` applies to an enabled configured model absent from the catalog. Its message is `<modelo> está habilitado en proveedores.json, pero el catálogo de esta sesión no lo ofrece: la selección lo excluye como no disponible`.
- `catalogo_sin_configurar` applies to a catalog model absent from the configuration and allowed by `modelos_prohibidos`. A disabled configured model still counts as configured. The message is `<modelo> figura en el catálogo, pero no está en proveedores.json`.

Automatic `cuota` adds a top-level `avisos` entry for each budget for the observed provider and quota source whose `limit_id` or `scope` has no matching meter. Its message is `<proveedor>: el presupuesto <id> no coincide con ningún medidor de esta lectura (<clave> <valor>): restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id`, where `<clave>` is `limit_id` or `scope` and `<valor>` is the raw string or compact JSON for non-string values (for example `(limit_id gemini-4-argon)` or `(scope null)`). The budget keeps `restante_pct: null` and `ventanas: []`. The notice applies only to the current automatic reading. Capacity files and the UI cache retain the budget observation, and manual readings emit no missing meter notice.

CLI defaults remain unchanged. The `orquestador` skill always passes `--sin-sandbox-autorizado` to `comando` and `lanzar`, and to `seleccionar` only for the writing roles `implementacion` and `integracion`. Read-only launches retain precedence over bypass, so selecting a read-only role with the flag could choose a candidate that lacks the network or command writes the task requires. See [ADR 0031](../decisions/0031-hosted-runs-and-workers-bypass-permissions.md). The [Claude Code plugin](claude-code-plugin.md) launches workers with `--sin-sandbox-autorizado`, `--brief=-` and `--progreso`.

### Launch progress

`lanzar --progreso` follows only the worker's own logs, the `OwnedLog` [transcript sources](normalized-event.md), and polls them every 400 ms. See [ADR 0040](../decisions/0040-launch-progress-from-owned-logs.md).

- Each line is UTF-8, ends in LF and is flushed at once.
- A final assistant message prints `asistente: <text>`.
- A tool call prints `herramienta: <name>: <summary>`, or `herramienta: <name>` when the summary is empty. The summary is the console command when there is one, else the input summary.
- Whitespace, C0 and C1 controls, U+200E, U+200F, U+202A–U+202E and U+2066–U+2069 collapse into one space. The text is cut at 1000 characters, and the name and the summary at 200 each. A cut appends `…`.
- Tool results, provisional text, status and user or system messages print nothing. Each event prints once.
- Every progress line precedes the final meta on stdout. Other stderr lines, such as `aviso: …` and `error: …`, do not start with `asistente: ` or `herramienta: `.

```text
herramienta: command_execution: cat src/main.rs
asistente: Lectura terminada.
```

### Launch meta

`lanzar` writes `meta.json` beside its logs and prints the final meta on stdout. Keys keep the legacy order: `argv, cwd, inicio, estado, timeout_s, stdout, stderr, pid, entorno?, fin, duracion_s, codigo_salida, salida_existe, metadatos?, causa_fallo?, aviso?, detalle_error?, reset_cuota?, salida_origen?, asignacion_id?`. A key marked `?` appears only when it applies, so a launch without the new cases keeps the legacy bytes.

- `estado` is `en_curso` while the worker runs, then `terminado`, `fallido`, `timeout` or `cancelado`.
- `codigo_salida` is the worker's exit code. The exit code of `orq` is separate: 0 only for `terminado`.
- `causa_fallo` is a key of the policy's `escalado.causas`, present only with `fallido` or `timeout` when the cause is unambiguous.
- The worker delivered when `salida` is a non-empty file at the end that did not exist before the launch or was modified after its pre-launch modification time, and `orq` did not write it. Comparing with the pre-launch file rather than the clock avoids the coarse file-time tick of Windows. When the adapter classifies the run as failed with cause `cuota` and the worker delivered, the meta has `estado: terminado`, no `causa_fallo`, and `aviso: "cuota"`. Without delivery the run stays `fallido` with `causa_fallo: "cuota"`.
- `detalle_error` is the adapter's error summary, present in any state when the adapter reports an error: whitespace and controls collapsed as in [launch progress](#launch-progress), cut at 300 characters with `…`. An Antigravity permission denial without a response produces `detalle_error` with the denied action and its path when available.
- `reset_cuota` is the quota reset as RFC 3339 UTC with `+00:00` and no fraction, present only with `causa_fallo: "cuota"` or `aviso: "cuota"` when the provider gives one. A relative reset such as `Resets in 1h1m3s` is added to `fin`. A reset the adapter cannot parse unambiguously is left out; the text stays in `detalle_error`.
- Quota errors are classified for Codex (`usage_limit_exceeded`, `usage limit`), Antigravity (stdout `result.error`, or the stderr `AGY_ERROR:` line when the result status is not `SUCCESS`, so a retried 429 that recovered is no quota; `RESOURCE_EXHAUSTED`, code 429, `quota reached`) and Kimi (the last stderr line matching the same shared patterns, only when the run did not end as `terminado`; not verified live). A relative reset accepts spaces between its units, as in `Resets in 1h 30m`.
- `orq` writes `salida` from the adapter's final message only when `salida` does not exist at the end, and then sets `salida_origen`. No adapter passes `salida` to the vendor CLI, so a report the worker wrote is never overwritten.
- With `--asignacion`, the automatic close writes `estado`, `causa_fallo`, `codigo_salida`, `duracion_s` and `fin`, and merges `aviso` and `reset_cuota`, when present, into the assignment's `metricas` object, keeping its other keys. An explicit `registrar cierre` that carries `aviso` or `reset_cuota` merges them the same way, into the stored object or, when it also carries `metricas`, into that object. Both must be text of at most 300 characters without a secret pattern, or the close exits 2 naming `cierre.aviso` or `cierre.reset_cuota`.
- A failure before the worker starts, such as an unreadable brief or a folder that cannot be created, prints no meta, exits 1 and writes `error: no se pudo acceder a <ruta>: <causa>` on stderr. Every I/O error of `lanzar` names its path this way. With `--asignacion`, such a failure, and a rejection with code 2, closes the assignment as `fallido` with `causa_fallo: "infraestructura"`, `duracion_s: 0` and `codigo_salida: null`, unless it is no longer `lanzado`. Errors found before the configuration is loaded, such as a usage error or an unreadable stdin brief, close nothing. A failure after the worker started, such as an unwritable PID, leaves the assignment `lanzado` for the orchestrator to close.

### Selection overrides

- `politica.json` may set `reserva_libre_antes_reset_min`, a number of minutes ≥ 0. When a provider budget is in reserve, keeps more than 0 % and every window at or below the reserve percentage resets within that many minutes from the selection's current time, and the value is above 0, the budget counts as pressure, not reserve, and the candidate's `limitaciones` say `reserva liberada: reset en N min`. The orchestrator reserve `reserva_orquestador_pct` is never released. Without the key nothing changes. The defaults set 120.
- `--forzar P/M --motivo TEXT` chooses that model. Both flags go together. The motive is 1–200 characters, not only whitespace, one line without control characters and without a secret pattern; it is checked before the history is opened, so a rejected motive records nothing and is not printed. The hard filters still apply: unknown, disabled, banned or forbidden model, provider disabled, role, read-only, write and sandbox needs; a forced model that fails one exits 2 with the reason. Evidence, quota reserve and concurrency are ignored, and each one that would have excluded the model is listed in `limitaciones`, such as `evidencia ignorada: <motivo>`. The result has `accion: "delegar"`, `exploracion: false`, `confianza` as computed for that model, and `motivo: "forzado por el orquestador: <motivo>; orq habría elegido <ref> (<motivo de orq>)"`, or `…; orq no habría elegido ningún modelo` when it had none. With `--registrar` the selection is recorded with that motive.
- When a candidate's median observed quota delta for a budget (`metricas.cuota[].delta_pct` with `observado: true`) is at least its remaining headroom above the reserve, and that headroom is above 0, its `limitaciones` say `consumo típico X % ≥ margen Y % en <presupuesto>`.
- The insufficient-evidence motive shows the deciding magnitude: `sin evidencia suficiente (peso efectivo <n_eff> < mínimo <M> para criticidad <c>; <N> tareas)`, or `evidencia no concluyente (cota inferior <lcb> < calidad mínima <F>; peso efectivo <n_eff>)` when the weight suffices.
- `politica.json` may set `familias_confirmacion_lanzamiento`, a list of non-empty family names matched against each model's `familia`, defaulting to `["claude-fable", "gpt-astra", "gemini-carbon"]` in the default seed and when absent from an older policy ([ADR 0045](../decisions/0045-launch-confirmation-families.md)). Candidates in a listed family are excluded from controlled exploration; if no other exploration candidate remains, selection returns the best equivalent without exploration. Whenever the chosen model belongs to a listed family, including with `--forzar` or an already authorized model, the output adds `requiere_confirmacion_lanzamiento: true` immediately after `autorizacion_pendiente` and appends `Confirmación: <proveedor>/<modelo> pertenece a la familia <familia>, que requiere confirmación del usuario en cada lanzamiento.` to `explicacion` before any `Aviso:` line; otherwise the key is omitted.

### Closing by task

`registrar cierre` accepts `tarea_id` and `proveedor` in place of `asignacion_id`, never together with it. It closes the only assignment in state `lanzado` with that task ID and provider, across executions, finding and updating it in one write transaction so a concurrent close or a new attempt is never overwritten. None or more than one exits 2 with a Spanish message naming the task and provider. The other fields and the answer `{ok}` are those of a close by ID. The Claude Code plugin uses it for native Claude subagents.

### Flow metrics

The metrics query never creates, migrates or writes the history and creates nothing beside it ([ADR 0041](../decisions/0041-flow-metrics-and-release-cutoff.md)). The data-root coordination that precedes it, described in the command row and in the [data contract](data.md#paths-and-coordination), is the only exception.

- It resolves `--db` to an absolute path. A history whose absence is confirmed is empty; an error while checking it is reported.
- It copies the history and its present `-wal` into a temporary directory and queries only the copy. On Windows the copy denies writers while it runs; on other platforms nothing excludes a writer during the copy.
- A `-journal` beside the history, or one found in the copy, exits 1 with a Spanish message to retry, because SQLite could not confine its recovery to the copy.
- A sharing conflict with another process that holds the history open exits 1 with a Spanish message to retry. Any other I/O error exits 1 with its cause.
- The temporary directory is closed explicitly after the copy is released. A failure to remove it keeps the main error's message and exit code, or exits 1 when it is the only error.

- `FECHA` is exactly `AAAA-MM-DD`, 10 bytes with a 4-digit ASCII year, and a valid UTC day, inclusive at both ends, compared with the date part of `ejecuciones.fecha`. An invalid day or `--desde` after `--hasta` exits 2 with a Spanish message. `--ejecucion` matches `ejecuciones.id` exactly. Filters combine.
- A missing history or `user_version` 0 is empty: `(sin datos)`, or JSON with zero totals and `ejecuciones: []`. An older schema exits 1 and asks to migrate it with `orq historial`, or with `orq migrar` when it is the previous skill's history. A newer schema is rejected as in every command.
- Assignments join their task by `(ejecucion_id, tarea_id)`. Roles `implementador`, `integrador` and `revisor` count as `implementacion`, `integracion` and `revision`.
- Each group, an execution or the total, has in this order: `asignaciones`; `por_rol` with `exploracion`, `implementacion`, `integracion` and `revision` always present, then any other role alphabetically; `revisiones_por_implementacion`, `revision / implementacion` rounded to 2 decimals or `null` without implementations; `duracion_s`, the sum of `duracion_s` with nulls as 0, rounded to 1 decimal; `estados` with `lanzado`, `terminado`, `fallido`, `timeout` and `cancelado` always present; `fallos`, assignments with a `causa_fallo`; `fallos_por_causa`, alphabetical; `revisiones` `{evaluadas, con_problemas}`, evaluations with source `revision` and those whose result is not `exito`; `usuario` `{evaluaciones, correcciones, intervenciones_humanas}`, evaluations with source `usuario` and the sums of corrections and human interventions over every evaluation of the group.
- JSON: `{filtro:{desde,hasta,ejecucion}, total:{ejecuciones, ejecuciones_con_asignaciones, ejecuciones_con_integrador, …group}, ejecuciones:[{id, fecha, estado, …group}]}`, executions ordered by `fecha` then `id`, absent filters `null`. An execution without assignments has zeros.
- Text: a table with `ejecucion  fecha  asign  expl  impl  integ  rev  rev/impl  dur_s  fallos  rev_eval  rev_probl  correc  interv`, one row per execution with the day only and a final `TOTAL` row, then a blank line and the summary below. `fallos por causa: ninguno` when there are none.

```text
ejecuciones: N (con asignaciones M, con integrador K)
estados: terminado A, fallido B, timeout C, cancelado D, lanzado E
fallos por causa: cuota X, infraestructura Y, permisos Z
revisiones con problemas: P de R
evaluaciones del usuario: U
```

### Exit codes

- `0` means success, including no selection and successful diagnostic output for `comprobar`. `lanzar` requires `terminado`. An unknown normalized quota may still have code 0.
- `1` means a runtime failure, non-completed launch, plan errors, unavailable automatic quota/catalog interface, invalid legacy command semantics identified in the matrix or a replacement conflict. Replacement conflicts include `migrar` with differing installed skill clones and existing differing data without `--sobrescribir`. Runtime failures produce bounded Spanish diagnostics on stderr. A launch reaching a terminal state and a plan validation failure still emit their JSON.
- `2` means parsing, configuration, adapter or history validation rejection, including enabling an unverified provider or referencing an unknown ID. Keep legacy domain error wording where documented. Clap formats Spanish usage errors. Neither full Python tracebacks nor arbitrary Python representation formatting form part of the Rust surface beyond the choices recorded in [ADR 0012](../decisions/0012-deliberate-python-differences.md).

Example:

```text
orq proveedor desactivar example
```

```json
{"proveedor":"example","habilitado":false,"estado_verificacion":"verificado"}
```

### Verification

Run the 103 ported cases without real quotas or real CLIs. Run `cargo test --locked -p orq-cli --test parity -- --include-ignored` with `ORQ_PYTHON_SKILL_DIR` and Python available. Use a fresh temporary copy per side. Set `PYTHONDONTWRITEBYTECODE=1`; pass explicit `--config`, `--politica`, `--db`, stub/fake PATH and protocol fixtures. Normalize only run-specific root paths, clock values, PIDs and differences explicitly mapped to ADRs. Assert number kinds, array order, exit codes, side effects and comparable JSON. For deterministic cases also check key order, indentation, newline and compatible stderr. Mark every P-001–P-205 as equivalent or deliberate with evidence. P-190 identifies the baseline and P-204 calls for version diagnostics and fixture-based checks, with any live smoke separately authorized.
