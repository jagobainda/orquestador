# Flow metrics and release cutoff

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): reading the legacy Python history and migrating it with `orq migrar` no longer apply.

## Context

Release 0.9.8 removes structure from the `orquestador` skill: mandatory delegated exploration, a mandatory integrator, intermediate reviews and pressure wording. Judging that change needs the same measurements before and after it, taken from the history without disturbing it while another `orq` process may be writing.

## Decision

- `orq metricas` reports per execution and in total: assignments by role, reviews per implementation, summed duration, assignment states, failures by cause, review evaluations with problems and user evaluations. The definitions are in the [CLI contract](../contracts/orq-cli.md#flow-metrics).
- Assignments join their task by `(ejecucion_id, tarea_id)`, since task IDs repeat across executions. The legacy role names `implementador`, `integrador` and `revisor` count as the current roles.
- The query never migrates or writes the history; only the data-root coordination that every command shares runs before it. It resolves `--db` to an absolute path and treats the history as empty only when its absence is confirmed. It copies the history and its present `-wal` into a temporary directory, and SQLite opens only the copy. Nothing is created beside the source and pending WAL transactions are read even without `-shm`. An `immutable=1` or `mode=ro` open of the source could miss rows a writer commits during the read, or create `-shm` and `-wal` beside it.
- On Windows the copy holds read handles that deny writers on every file, as migration does for the legacy source, so the report is one consistent snapshot. A sharing conflict with a writer exits 1 asking to retry, and other I/O errors keep their cause. Other platforms have no such exclusion, so a writer during the copy can make the snapshot inconsistent.
- A `-journal` exits 1 asking to retry. The first check looks beside the source before copying, and the second looks in the copy before SQLite opens it. Its recovery can follow a super-journal path outside the temporary directory, so it cannot be confined to the copy. Migration keeps its own handling.
- The temporary directory is closed explicitly once the copy's connection is released. A removal failure is reported with the main error, if any, so a leftover copy of the history is never silent.
- An older schema is refused instead of migrated, and the legacy Python history is read the same way.
- When `--config`, `--politica` or `--db` uses the default data root, `metricas` loads its context under the shared root lock like every command. That may create `data.lock` in the root and first completes a pending replacement recovery ([ADR 0028](0028-data-integrity-guards.md)). Reading a root halfway through a replacement would report a mix of two generations.
- The cutoff for 0.9.8 is its release day, 2026-12-12. Before is `orq metricas --hasta 2026-12-12` and after is `orq metricas --desde 2026-12-13`.

## Consequences

Comparisons use whole UTC days, so executions started on the release day count as before. An older schema must be migrated first with `orq historial`, or with `orq migrar` when it is the previous skill's history. A report costs one copy of the history in the temporary directory, and a busy history needs a retry.
