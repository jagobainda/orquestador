# CLI contract

The authoritative oracle is the `.claude` clone of the skill and the Phase 2 matrix `informes/E2a-paridad.md` (P-001–P-205), complemented by `informes/E2a-modulos.md`. These reports are in the execution scratchpad. Freeze the same Spanish subcommands, flags, ordering and JSON keys. Document exceptions in [ADR 0012](../decisions/0012-deliberate-python-differences.md) and the associated ADRs. Phase 0 freezes this surface in the clap definitions.

`orq [--config PATH] [--politica PATH] [--db PATH] <command>`. Options precede the command. A `--db` naming the legacy Python history is read-only ([data contract](data.md#legacy-sqlite-v3)). Brackets indicate optional flags. Only `--add-dir`, `--brief` and `--excluir` repeat. JSON arguments accept an inline object starting with `{` after leading whitespace, a UTF-8 file or `-` for stdin. Help at each level and `orq --version` return 0 without loading data. Legacy commands validate configuration before dispatch. Migration validates its source instead. The provider toggle uses the same validation before commit.

| Command and arguments | Stdout and effects | Matrix |
| --- | --- | --- |
| `validar` | `{ok,proveedores,categorias}`. | P-031–036 |
| `comprobar [--orquestador P] [--capacidad PATH] [--catalogo]` | Map provider ID to integration availability, optional catalog and version notices. When supplied, updates capacity. | P-037–048 |
| `capacidad --orquestador P/M --capacidad PATH` | Full capacity object. Sets orchestrator/model verification and retains unrelated fields. | P-049–053 |
| `cuota [--presupuesto B] [--restante NUM] [--fuente TEXT] [--hora ISO] [--proveedor P] [--capacidad PATH]` | `{lectura,presupuestos,avisos}`. Manual budget has precedence and requires remaining percentage. Automatic lookup uses the first integration that supports quota. Updates an explicit capacity file and the default-root UI observation cache when applicable. | P-054–079 |
| `modelos --proveedor P` | First supported catalog as a JSON list. | P-080–084 |
| `comando --proveedor P --modelo M --rol R --repo PATH [--orquestador P] [--scratch PATH] [--salida PATH] [--brief-ref PATH] [--add-dir PATH] [--solo-lectura] [--sin-sandbox-autorizado]` | CLI `{argv,entorno,stdin}` or native `{herramienta,model,effort?,nota}`. Shows the launch plan, with no spawn. Its only writes are the `data.lock` coordination file that the shared lock creates when a default data-root file is used, which parity recognizes, and the recovery of an interrupted replacement ([data contract](data.md#paths-and-coordination)). Engine resource paths name the location `lanzar` materializes ([ADR 0014](../decisions/0014-engine-provider-resources.md)). | P-085–104 |
| `lanzar` with all `comando` flags plus `--brief PATH\|- --meta PATH [--timeout SECONDS] [--asignacion N] [--progreso]` | Concatenates briefs in input order. `--brief -` reads one brief block from UTF-8 stdin and places it at its position among the briefs; at most one `-`. Blocks through worker exit. Writes legacy meta, logs, adapter brief and report as applicable. Emits final meta with outcome and optional assignment close. With `--progreso`, while the worker runs, stderr receives one [progress line](#launch-progress) per final assistant message and tool call. Stdout is unchanged. A stale cancellation marker is removed before the worker starts. | P-105–128; `-` and `--progreso` new |
| `cancelar --meta PATH` | Writes the legacy cancellation marker. `{solicitado:true,meta:PATH}`, also when no launch is running; the next `lanzar` with that meta removes the marker before it starts. A missing parent folder is a runtime failure. | P-129–131 |
| `seleccionar --tarea JSON [--capacidad PATH] [--ejecucion ID] [--autores P/M,P/M] [--excluir P/M,...] [--fallo P/M:CAUSE] [--sin-exploracion] [--sin-sandbox-autorizado] [--registrar] [--detalle]` | `{tarea,accion,elegido,exploracion,confianza,requiere_autorizacion_usuario,autorizacion_pendiente,motivo,limitaciones,candidatos,explicacion,avisos?,seleccion_id?}`. Registration requires execution ID. No eligible model is a successful selection result. | P-132–152 |
| `registrar TIPO --datos JSON` | `ejecucion → {ejecucion_id}`, `fin-ejecucion → {ok}`, `tarea → {ok}`, `asignacion → {asignacion_id}`, `cierre → {ok}`, `evaluacion → {evaluacion_id}`. Field/transaction rules in matrix. | P-153–171 |
| `stats [--proveedor P] [--modelo M] [--categoria C] [--json]` | Table and explanatory line, or JSON array of evidence projected by provider/model/version/category. Full row in P-174. | P-172–176 |
| `historial [--ultimos N] [--json]` | Default 20. Table with orphan warnings or array with optional `proceso_vivo`. Full row in P-179. | P-177–180 |
| `metricas [--desde FECHA] [--hasta FECHA] [--ejecucion ID] [--json]` | Read-only flow metrics per execution and in total, see [flow metrics](#flow-metrics). Like every command, when `--config`, `--politica` or `--db` uses the default data root it first takes the shared root lock, which may create `data.lock` there, and completes a pending replacement recovery. | New |
| `validar-plan JSON` | `{errores,avisos}`; no history access. | P-181–183 |
| `modelo ACCION [--proveedor P] [--modelo M] [--motivo TEXT] [--capacidad PATH] [--criticidad CRIT] [--solo-version] [--json]` | `listar` and `pendientes` return table or row arrays as in P-185/186. `autorizar` and `banear` return `{proveedor,modelo,version,estado,fecha,motivo}`; `desbanear → {proveedor,modelo,desbaneados}`. | P-184–189 |
| `proveedor activar ID`, `proveedor desactivar ID` | `{proveedor,habilitado,estado_verificacion}`. Updates only the enabled flag using the data contract. | New |
| `migrar --desde DIR [--historico PATH] [--sobrescribir]` | `{ok:true,cambiado,avisos}`. Sources, idempotency and backups in the data contract. Overrides `--config`, `--politica` and `--db` are incompatible with migration. | New |

`R` is one of `exploracion, implementacion, integracion, revision`. `CRIT` is `baja, media, alta, critica`, default `media`. Preserve the exact absence/null conventions, pretty JSON with order and UTF-8, numeric shapes and the legacy text tables per P-007–010 and P-027. Legacy timestamps are UTC ISO 8601 with `+00:00`, without fractions except where P-026 preserves them.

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
