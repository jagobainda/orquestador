# Legacy migration sources

Superseded by [ADR 0051](0051-retire-python-prototype.md).

## Context

The two installed skill clones carry old SQLite copies. The real legacy engine reads a different file.

## Decision

Read configuration from --desde and compare both installed copies as normalized JSON when available. Choose the active legacy history via --historico, ORQUESTADOR_HISTORICO or %LOCALAPPDATA%\\orquestador\\historico.sqlite3. Stage a writable snapshot without modifying the source. Apply schema migrations, compare logical data for idempotence and require --sobrescribir with backup on differing existing data.

## Consequences

Clone JSON disagreement, a busy legacy source and unsupported schema fail before replacement. Old skill history copies are reported as ignored. The final live migration and skill swap remain under user confirmation.

## Snapshot and idempotence

- The source database, `-wal` and `-journal` are copied with `FILE_SHARE_READ`, keeping every handle open until the copy ends, so an open writer makes the migration fail. A hot `-journal` makes the read-only `VACUUM INTO` fail, which is deliberate. The staging copy is a standalone `VACUUM INTO` snapshot and nothing is created beside the source.
- Logical equality compares `user_version` and the rows of every table ordered by all columns, because `VACUUM` may renumber rowids. Equal data reports `cambiado: false` and writes nothing.
- A clone counts as present per file, so a clone already reduced to Markdown does not block. A missing history source is an error, not an empty history.
- Replacing existing data adds the warning `datos anteriores guardados en <backup>`, and an older schema adds `histórico migrado del esquema N al 3`.
- `orq migrar` reads `LOCALAPPDATA` and `USERPROFILE` from the environment like Python (`os.environ` and `Path.home()`), while the data root uses the known-folder API. Tests redirect the migration sources through those variables.
