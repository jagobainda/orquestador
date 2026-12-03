# Portable ZIP snapshots

## Context

Export must include committed WAL history and avoid machine-local records or credentials.

## Decision

Use VACUUM INTO to obtain a consistent standalone database under the portable data lock. Put it with the two configuration files and manifest in a strict four-entry ZIP. Validate and stage import, require confirmation and save a rollback backup before replacement.

## Consequences

No sidecars or local app sessions travel with the ZIP. Fixed entries and size limits bound extraction. Replacement needs a recovery record for interruption between file swaps.

## Replacement and recovery

- The intent file `backups/replace.json` names the backup generation. A generation is `backups/<UTC>-<uuid>/`, and its `backup.json` file list marks it complete. The database is backed up with `VACUUM INTO` and checked with `integrity_check`.
- `recover` restores the whole generation: it copies files back, skips byte-identical ones by SHA-256 and deletes files that did not exist before. Only then does it remove the intent. It can therefore undo an import that finished but did not remove the intent, which is deliberate. `export`, `commit_import` and `replace` call `recover` first.
- The import preview is bound to exact bytes. SHA-256 digests are computed at preparation and checked on the same-volume copy just before the rename, so the manifest needs no hashes. The server keeps a single preview slot; a new preview replaces the previous one.
- Schema drift is checked against an in-memory reference built from `SCHEMA_V1..V3` through `sqlite_schema` and the `table_xinfo`, `foreign_key_list`, `index_list` and `index_xinfo` pragmas. `CHECK` constraints are not compared, since no pragma exposes them and textual DDL comparison is out of contract.
- Credential keys are validated only in the configuration documents. Database cells of type TEXT or BLOB are scanned with the secret pattern only, because the key pattern would reject legitimate metrics such as `tokens` or `cache_read_tokens`.
