# Data integrity guards

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the import base revision no longer exists. Partly superseded by [ADR 0051](0051-retire-python-prototype.md): the foreign `--db` guard and the legacy history resolution no longer apply.

## Context

The portable set can be replaced while other processes read it, `--db` can name the legacy Python history, and the first configuration install publishes two files. Each case can leave mixed, foreign or partial data that the next operation trusts.

## Decision

- `portable::lock_shared` replaces the plain shared lock for the portable set. When `backups/replace.json` exists it drops the shared lock, recovers under the exclusive lock and retries. The provider toggle recovers after taking the exclusive lock.
- The legacy history is resolved as the Python skill resolves it, from `ORQUESTADOR_HISTORICO` or `LOCALAPPDATA` with the known folder as fallback. A `--db` is foreign when its canonical, case-folded form lies under the legacy folder or equals that variable. Foreign reads use `mode=ro&immutable=1` and reject a non-empty `-wal`, because an immutable connection ignores it, and an older schema, because migrating would write. Foreign writes are rejected before SQLite opens the file.
- The import base revision adds a SHA-256 of the history's logical content: user version and every table's rows in column order, read through SQLite. Committed WAL transactions change it and checkpoints do not.
- The worker identifies the history generation by the assignment row it read at start (`ejecucion_id`, `tarea_id`, `intento`, `inicio`). Each brief write reopens the history, holds the shared lock for the root history and writes only while that row is unchanged.
- The default install writes `defaults.pending` before publishing. While that marker exists, the next install publishes the missing defaults without overwriting and then removes it.

## Consequences

Hard links to the legacy history are not detected. A legacy history with an unconsolidated WAL is unreadable through `--db` until the skill closes it. Preview and commit each read the whole history once. Re-importing an export that contains the same assignment row counts as the same generation, so the worker still closes it. An import that replaces the history mid-run leaves the assignment `lanzado` in the backup and unrecorded in the new history, with one stderr line.
