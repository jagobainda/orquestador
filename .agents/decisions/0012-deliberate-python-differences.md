# Deliberate Python differences

Superseded by [ADR 0051](0051-retire-python-prototype.md). Earlier partly superseded by [ADR 0038](0038-providers-only-interface.md): the hosted run handoff row no longer applies.

## Context

The P-001–205 matrix is the compatibility baseline. Several observed defects would cause unsafe or misleading behavior in the new engine.

## Decision

| Matrix | Deliberate behavior |
| --- | --- |
| P-001, P-003–004, P-011–012, P-028, P-199 | Use clap's Spanish usage/validation surface and safe runtime diagnostics. Retain codes and compatibility-sensitive domain fields and known key-lookup wording, including documented key quotes. Replace Python traceback and unstable parser diagnostics. Version suggestions and help point to orq. |
| P-017–021, P-087, P-135, P-139, P-151, P-202 | Read-only queries never stamp the current schema or create an absent database. Writes initialize it, and writable upgrades use explicit migrations. Configuration, history and resource routes follow ADRs [0004](0004-local-data-root.md), [0005](0005-sqlite-legacy-schema.md) and [0014](0014-engine-provider-resources.md). ORQUESTADOR_HISTORICO selects the migration source only. |
| P-017, P-087, P-202 | A `--db` that resolves to the legacy Python history is opened only with `mode=ro&immutable=1`. An older schema, a non-empty `-wal` or any write exits 2 without touching it ([ADR 0028](0028-data-integrity-guards.md)). |
| P-018–019, P-031 | When `--config` or `--politica` is omitted and the data root has no such file, exit 1 with `error: no hay configuración en <raíz>; impórtala con 'orq migrar --desde <carpeta de la skill>' o abre la aplicación`. An explicit missing file keeps the Python `Configuración no válida` diagnostic and code 2. |
| P-023, P-024, P-029, P-126, P-128, P-195 | Resolve trusted native delegates for known batch shims, apply the legacy metacharacter checks, and use an owned job with unconditional cleanup after a partial launch. |
| P-037–048 | `comprobar --catalogo` reports enabled configured models absent from a successful catalog and policy-allowed catalog models missing from the configuration in `avisos_catalogo`. Omit the field for an unavailable catalog or an empty difference. In the capacity file, a successful catalog replaces prior `<provider>: el catálogo ofrece …` notices for that provider with the current ones while keeping other notices. |
| P-034 | An effort in a model's `esfuerzos` that is absent from `orden_esfuerzos` is named in the error. The diagnostic tells the user to remove it from `esfuerzos` or add it to `orden_esfuerzos`. |
| P-054–058 | `cuota` also merges its budget observations into the data-root `capacity.json`. That application cache keeps only `presupuestos`. |
| P-054–079 | Automatic `cuota` replaces prior `<provider>: medidor …` notices for the queried provider in the capacity file with the current reading's notices, keeping other notices. It also adds a notice to stdout `avisos` for each budget with a `limit_id` or `scope` matcher that receives no windows in the current reading. Its remaining quota stays unknown. The missing-meter notice expires with the reading, so the capacity file and the UI cache contain no copy of it. |
| P-094 and P-117 | Claude CLI emits stream-json and records its session, per [ADR 0008](0008-claude-worker-stream.md). |
| P-095 and P-117 | Codex emits structured stdout, records its thread and summed `turn.completed` token usage (`entrada`, `salida`, `pensamiento`, `cache_leida`, `total`), per [ADR 0010](0010-jsonl-tail-and-correlation.md), and adds `--skip-git-repo-check` when `--repo` has no `.git` ancestor. |
| P-096–097 and P-117 | Antigravity and Kimi add existing `~/.claude/skills` and `~/.agents/skills` to `--add-dir` in order `scratch`, `~/.claude/skills`, `~/.agents/skills`, extras ([ADR 0046](0046-readable-skill-roots.md)). Kimi `metadatos.tokens` counts `entrada` without `inputCacheRead`, records that cache read as `cache_leida` and adds `total`, omitting `tokens` when no valid usage exists. |
| P-098 | Test simulation uses a fake executable shipped with the tests and located by `ORQ_SIMULATED_BIN` ([adapter contract](../contracts/provider-adapter.md)). Keep simulation fixture semantics and the explicit test env guard. Production distribution has no Python fixture dependency. A missing, relative or non-file `ORQ_SIMULATED_BIN` makes the probe report `ok: false` and `comando`/`lanzar` exit 2. A request without `--salida` is an invalid request with code 2 instead of a `TypeError`. The fake writes its report with LF. A quota file loses keys outside the snapshot shape. |
| P-105–128, P-181–183 | Only with a valid hosted run handoff context, `lanzar` also writes its launch record and a `validar-plan` without errors also writes the plan snapshot. Stdout and exit codes are unchanged. A handoff write failure adds one stderr line. Without the context there is no difference. |
| P-107 | `lanzar` validates absolute `repo`, `scratch`, `salida` and `add_dir` paths before writing the file brief `<meta>.brief.md`. An invalid path leaves no brief file behind. |
| P-117 | Any adapter error while reading metadata, not only an OS error, becomes `{"error": …}`. The final report is computed once and reused for the classification. The launch opens the history only for the assignment read and the PID and closure writes. It skips the writes and adds one stderr line when the assignment row changed ([ADR 0028](0028-data-integrity-guards.md)). |
| P-121, P-162, P-197 | Automatic closure updates lifecycle fields; explicit close updates present fields. Omitted values preserve existing metrics, evidence, exit and timings; explicit null clears nullable ones. |
| P-140 | The tie-break reproduces CPython's `count_run` and `binarysort` for up to 63 equivalent candidates. With 64 or more it fails with `el desempate admite hasta 63 candidatos equivalentes` instead of falling back to merges. |
| P-031–036, P-184–189 | Validate the optional `equivalente_claude` tier and expose it through `modelo equivalente` ([ADR 0044](0044-selection-overrides.md)). |
| P-031–036, P-139 | Validate the optional reserve release interval and apply it to provider budgets before reset ([ADR 0044](0044-selection-overrides.md)). |
| P-132–152 | Support manual selection with `--forzar` and retain its motive with the automatic alternative ([ADR 0044](0044-selection-overrides.md)). |
| P-132–152 | Exclude reviewers who share a model ID or configured family and version with an author, including across providers. Use the same identity for independence and keep explicit exclusions scoped to their exact references ([ADR 0048](0048-reviewer-model-identity.md)). |
| P-031–036, P-132–152, P-201 | Validate the optional `familias_confirmacion_lanzamiento` list (defaulting to `["claude-fable", "gpt-astra", "gemini-carbon"]` when absent), exclude listed families from controlled exploration while keeping the exploration fraction rule for other families, and emit `requiere_confirmacion_lanzamiento: true` with the `Confirmación:` explanation line whenever a listed family is chosen ([ADR 0045](0045-launch-confirmation-families.md)). |
| P-139 | Report median observed consumption against headroom above the active reserve. |
| P-054–058 | Automatic `cuota` exits 2 without probing a disabled provider. Manual budget readings are still accepted. |
| P-133, P-156 | Validate selection categories and subcategory even without registration, with the same code and diagnostics as task registration. |
| P-135, P-145–148 | Selection reasons distinguish low effective weight from a lower confidence bound below the quality floor. Low-confidence explanations include effective weight. |
| P-155, P-190 | Help lists the `seleccionar` override flags and the input fields for each `registrar` kind. |
| P-161 | Explicit closure accepts an unambiguous launched assignment by task ID and provider across executions, in addition to the legacy assignment ID. |
| P-105–128 | `lanzar` creates the missing folders of meta, report and scratch, and every I/O error names its path as `no se pudo acceder a <ruta>: <causa>`. With `--asignacion`, a failure before the worker starts or a code 2 rejection closes the assignment as `fallido`/`infraestructura`; Python left it `lanzado` ([ADR 0043](0043-launch-outcome-and-quota-warning.md)). |
| P-105–128, P-194 | Codex receives no `-o <salida>`: `orq` writes the report from the last agent message only when the worker did not, with `salida_origen`. The meta adds `aviso`, `detalle_error` and `reset_cuota`; a quota failure after the worker delivered its report is `terminado` with exit 0 ([ADR 0043](0043-launch-outcome-and-quota-warning.md)). Cancelled launches and unclassified external terminations (`-1`/`0xFFFFFFFF`, `0xC000013A`, POSIX signals) record `causa_fallo: "infraestructura"`. Automatic and explicit closures merge valid `tokens` into `asignaciones.metricas`. |
| P-163–165 | `registrar evaluacion` with `fuente: revision` rejects an evaluator sharing the assignment author's canonical model identity across providers ([ADR 0048](0048-reviewer-model-identity.md)). |
| P-154, P-156, P-161, P-165–166 | The shared secret pattern also recognizes Google API keys (`AIza` and 35 characters from `[0-9A-Za-z_-]`), so those texts are rejected where Python records them. |
| P-190 | Use the .claude clone, including seleccionar --sin-sandbox-autorizado. Clone JSON compatibility is evaluated independently. |
| P-191 | Use deterministic optional-version ordering without mixing incomparable types. Preserve scored rows and their aggregate operational count. When a reference has no scored samples, emit a version-null operational-only row per observed matching category with exactly `version: null`, `tareas: 0`, `n_eff: 0.0`, `media: 0.5`, `lcb: 0.025`, `fiabilidad: null`, `duracion_mediana_s: null`, `cuota_mediana: {}`, `complejidad_media: null`, `contradicciones: 0`, `fuentes: []` and `fallos_operativos` set to the reference's count. |
| P-192 | App-server deadline becomes a typed adapter error. Where the catalog command surfaces that error, exit 2. A Codex quota deadline yields an unknown observation and code 0. |
| P-193 | Quota deadlines for Claude and Antigravity yield unknown snapshots with warnings and code 0. |
| P-194 | Omit both -o and its value when Codex has no --salida. |
| P-196 | Reject --registrar without --ejecucion before opening history. Preserve the diagnostic and code 1. |
| P-198 | A missing slash in capacidad yields a Spanish diagnostic with code 1. Invalid legacy JSON/type/split exceptions also yield stable Spanish diagnostics, preserving their documented runtime code. |
| P-200 | Reject the forbidden trabajador weight with the effective legacy validation rule. Drop the unreachable branch. |
| P-201 | Make exploration explicitly disabled without execution-scoped history, preserving Python's conservative eligibility in that case. With an execution, keep the same ratio rule. |
| P-203 | Repair the broken quota table in the Markdown transition. |
| P-204 | Compare the recorded CLI contracts using fake fixtures. Surface installed version differences through comprobar. |
| P-205 | Read both encodings and keep legacy ASCII escaping for new tareas.categorias values. |
| All commands (line endings) | orq writes stdout and stderr with LF line endings on every platform. Python text mode writes CRLF on Windows. JSON consumers are unaffected; parity fixtures normalize CRLF to LF. They also compare the oracle's Kimi and Antigravity templates with the embedded resources after that normalization, because a Windows checkout with `core.autocrlf` rewrites the oracle copy with CRLF. |

## Consequences

Parity fixtures independently assert these branches. Normalize only the specific differences recorded here and in the linked decisions. Retain all other matrix behavior and mark each point with its verification evidence.
