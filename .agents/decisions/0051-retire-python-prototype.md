# Retire the Python prototype

## Context

Orquestador started as a Python prototype, `orq.py` inside the skill, with PowerShell scripts. The Rust engine was built against it: the P-001–P-205 matrix, a differential suite that ran both sides, reference outputs captured from Python and helpers that reproduced Python's `repr`, type names, truthiness, number formatting, text-mode line endings, `json.dumps` separators and CPython's sort for the selection tie-break. `orq migrar` imported the prototype's configuration and history, and a `--db` guard kept that history read-only.

Nobody runs the prototype any more and its data has been migrated. Keeping parity forced Python formats on every message, a 63-candidate limit on the tie-break and code whose only purpose was a tool that no longer exists.

## Decision

- Remove the differential parity suite, its Python harness and the tests that read `ORQ_PYTHON_SKILL_DIR`. The contracts and their Rust tests are the oracle. Reference outputs are kept under neutral names and regenerated from the Rust binary.
- Remove `orq migrar`, `ORQUESTADOR_HISTORICO`, the resolution of `%LOCALAPPDATA%\orquestador` and the foreign `--db` guard. Every `--db` opens like the default history and takes the same `data.lock`. A data root without configuration exits 1 and tells the user to open Orquestador Desktop, which installs the defaults on startup, or to copy `proveedores.json` and `politica.json` into it.
- Keep the SQLite schema migrations (`SCHEMA_V1..V3`, `user_version`), which also create new databases and validate the schema, and the replacement and recovery primitive with its shared lock.
- Present diagnostics in Rust's idiom instead of Python's: quoted lists `'a', 'b'` instead of tuple and list `repr`, JSON values and JSON type names instead of `None`, `True`, `{'k': v}` or `NoneType`, direct Spanish messages instead of `KeyError` text, `Path::display` and `Debug` for paths and arguments, and `Debug` for floats.
- Read booleans as booleans. Task, plan, capacity and stored quota observation flags are `bool` with absent or `null` meaning `false`; policy flags must be booleans; `version_esquema` must be the integer `1`; equality and numbers follow `serde_json::Value`. Every value the defaults and the current configuration use is still accepted.
- Keep stored data compatible: timestamps stay `YYYY-MM-DDTHH:MM:SS+00:00`, rounding keeps its results, JSON keys and shapes of the CLI, the HTTP API and `meta.json` do not change. Files `orq` writes use LF on every platform, and JSON stored in SQLite is written by `serde_json`; every reader parses it.
- Sort equivalent candidates with the standard stable sort over keys computed once per candidate, each a total order: independence, quota state, read-only rank for reviews, reliability band relative to the best known reliability within the margin, confidence, median consumption of one shared budget, tier, quota headroom, median duration, then provider ID and model ID. Unknown values sort last. There is no candidate limit and the result does not depend on configuration order.
- Rename what carried Python or legacy names only by inheritance: the core `python` module becomes `text` and `time`, the history store is `store/history`, the simulated adapter's executable is `simulado`.

This ADR supersedes ADRs 0012 and 0013. The behavior ADR 0012 recorded as differences from Python is now described by the contracts and the ADRs it links, without reference to the matrix. It supersedes in part:

- 0004: rejecting overlap with the legacy Python directory.
- 0011: preserving the Python budget identifiers and the parity scope.
- 0028: the foreign `--db` guard and the legacy history resolution.
- 0038: keeping the replacement primitive for `orq migrar`.
- 0041: reading the legacy Python history and migrating it with `orq migrar`.
- 0020, 0024 and 0037: their references to `orq.py`, the Python reference and the parity suite.

## Consequences

Messages, explanations and the tie-break among equivalent candidates change, so the next release notes must list the new formats. Old Python histories can no longer be imported; a data root is filled by the app's defaults or by copying the three files. A `--db` pointing at a file another tool owns is opened like any history, so callers must not point it at such a file. Reference outputs no longer prove equality with Python; they pin the Rust behavior and change only with an intended format change.
