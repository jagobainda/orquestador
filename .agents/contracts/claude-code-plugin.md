# Claude Code plugin contract

The `orquestador` plugin in `claude-plugin/orquestador/` runs Codex, Antigravity and Kimi workers through `orq lanzar` as native Claude Code subagents. `claude-plugin/` is its local marketplace. The plugin's TypeScript hooks module answers each turn of these subagents itself and never calls the model, so a worker spends no Claude tokens. See [ADR 0039](../decisions/0039-workers-as-native-subagents.md).

## Agent types

- The type is `orquestador:<provider>`, with `<provider>` one of `codex`, `antigravity` and `kimi`, each defined by `agents/<provider>.md`. The provider comes from the type, never from the prompt.
- The Agent `description` starts with `[<task ID>] `, the ID of the plan task.
- The first line of the Agent `prompt` is a one-line JSON object, the header. The rest of the prompt, when not blank, is the track block of the brief. The plugin passes it to `orq lanzar` on stdin as `--brief=-`, after the header's `briefs`.

## Header

Keys are Spanish, like the CLI.

| Key | Type | Required |
| --- | --- | --- |
| `modelo` | string | yes |
| `rol` | `exploracion`, `implementacion`, `integracion` or `revision` | yes |
| `repo` | absolute path | yes |
| `meta` | absolute path of `meta.json` | yes |
| `salida` | absolute path of the report | yes |
| `esfuerzo` | string, shown in the row only | no |
| `briefs` | array of absolute paths, in order | no |
| `scratch` | path | no |
| `add_dir` | array of paths | no |
| `asignacion` | integer | no |
| `timeout` | integer, seconds | no |
| `solo_lectura` | boolean | no |
| `politica` | local absolute path of a `politica.json`: a drive path (`C:\` or `C:/`) or one leading `/` | no |

A first line that is not a JSON object, an unknown key, a wrong type or no brief at all, neither `briefs` nor a track block, launches nothing. The subagent answers with a Spanish error text that starts with `orquestador: `.

`politica` rejects UNC paths (`\\server\share\…`, `//server/share/…`, `/\…`) and device paths (`\\.\…`, `\\?\…`) with `orquestador: cabecera no válida: «politica» debe ser una ruta absoluta local`, so a header cannot make `orq` open a remote share or a device. `repo`, `meta`, `salida` and `briefs` keep their absolute path rule.

Header strings, including list items, reject C0 and C1 controls (U+0000–U+001F and U+007F–U+009F), U+200E, U+200F, U+202A–U+202E and U+2066–U+2069. The subagent answers with `orquestador: cabecera no válida: …`.

## Launch

The plugin spawns `orq` without a shell, in `repo` as the working directory, and always writes options as `--key=value` so a value can never be read as an option:

```text
<orq> [--politica=<politica>] lanzar --sin-sandbox-autorizado --orquestador=claude --proveedor=<p> --modelo=<m> --rol=<r> --repo=<repo> --meta=<meta> --salida=<salida> [--scratch=<s>] [--add-dir=<d>]* [--brief=<b>]* [--brief=-] [--asignacion=<n>] [--timeout=<n>] [--solo-lectura] --progreso
```

`<orq>` is the plugin's `orqPath` option from `userConfig`, `orq` by default. `politica` goes as the global option `--politica=<ruta>` before `lanzar`, so the worker launches with that policy. In a night execution it cannot relax the confirmation families: confirmation-family launches need a [registered authorization](orq-cli.md#registered-authorizations) ([ADR 0054](../decisions/0054-registered-launch-authorizations.md)).

## Output

- While the worker runs, each stderr line of `orq lanzar --progreso` is shown live in the subagent as a `thinking` chunk. Thinking chunks never reach the orchestrator. Progress lines read `asistente: <text>`, `herramienta: <name>[: <summary>]` or `latido: <seconds> s` (periodic keepalive while the worker is alive without model output so Claude Code's 600 s stream watchdog does not abort the subagent), at most 1000 characters of text and 200 of name and summary, as the [CLI contract](orq-cli.md#launch-progress) specifies. Before launching, one more `thinking` chunk shows the argv.
- At the end, the subagent answers with one text block ending in the status line `orq lanzar: <state>[ · causa <causa_fallo>][ · aviso <aviso>][ · reset <reset_cuota>][ · tokens <total> (entrada <e>, caché <c>, salida <s>, pensamiento <p>)] (orq <n>, trabajador <w>, <d> s de <t> s, meta <path>)`. `<n>` is the exit code of `orq`, `<w>` the meta's `codigo_salida`, each `-` when absent, and `<t>` the meta's `timeout_s`; without a numeric `timeout_s` the part reads `<d> s`. Each bracketed part appears when the meta has that string key ([launch meta](orq-cli.md#launch-meta)). The `tokens` part appears when `metadatos.tokens` has at least one non-negative integer count, omitting absent parts and using `entrada + salida` when `total` is omitted; without `tokens`, the line is unchanged.
- The plugin reads `salida` only when `orq` exits with a code other than 2 and stdout contains a meta JSON object with a string `estado`. When the file is readable, its content comes first.
- When the meta has a string `detalle_error`, the line `detalle: <detalle_error>` directly precedes the status line.
- For code 2 or missing meta, the status line is preceded by at most the last 20 stderr lines starting with `error: ` or `aviso: `. Stderr progress and `latido: ` lines are only shown as `thinking`. A process start failure includes the reason in the status line.
- Meta strings shown in the answer have whitespace and controls collapsed as in [launch progress](orq-cli.md#launch-progress) and are cut at 300 characters with `…`. A string left empty after collapsing counts as absent.
- The subagent emits no `tool` chunks. When `metadatos.tokens` carries at least one of `entrada`, `salida` or `cache_leida`, `usage` in the `stop` chunk and in the turn result is `{input_tokens: entrada, cache_read_input_tokens: cache_leida ?? 0, cache_creation_input_tokens: 0, output_tokens: salida, model: "<provider>/<modelo>"}` (missing `entrada`/`salida` as `0`); otherwise `usage` is `null`. The agent's `usage` (`AgentInfo.usage`) and `/cost` exclude responses a hook makes up, so no Claude quota is spent or billed; the answer only enters the orchestrator's context as the Agent result. See [ADR 0047](../decisions/0047-worker-token-usage.md).

## Shown model

The agent files declare `model: haiku`. An `agent.spawn` hook for the `orquestador:<provider>` types reads the header from the spawn's `prompt`, runs `<orq> modelo equivalente --proveedor=<p> --modelo=<m>` without a shell and, when the answer's `equivalente_claude` is `fable`, `opus`, `sonnet` or `haiku`, spawns with that `model`, so the Agent map row shows the worker's Claude tier. An invalid header, a failure of `orq`, a `null` or any other value keeps the declared model. See [ADR 0042](../decisions/0042-worker-display-model-and-native-close.md).

## Native Claude subagents

An `agent.report` hook handles every report for the main conversation, without `parentAgentId`, whose subagent type does not start with `orquestador:`; a report a nested subagent sends to its parent never closes anything. When the agent's `description`, from `$.agent.list()`, starts with `[<task ID>] `, where the ID is 1–80 characters without whitespace or `]`, the plugin runs `<orq> registrar cierre --datos=<json>` without a shell, in the agent's `cwd`, with `{"tarea_id":<ID>,"proveedor":"claude","estado":<state>,"duracion_s":<seconds>}` for `completed` and additionally `"causa_fallo":"infraestructura"` for `failed` and `stopped` ([closing by task](orq-cli.md#closing-by-task)). `<state>` maps the report status `completed` to `terminado`, `failed` to `fallido` and `stopped` to `cancelado`. `<seconds>` runs from the agent's `startTime` to the report, never below 0, rounded to one decimal. Any failure of `orq`, including no matching `lanzado` assignment, is ignored. The hook always delivers the report unchanged.

## Cancellation and resume

- When the dispatch is aborted through `next.signal` or closed while `orq` runs, the plugin runs `<orq> cancelar --meta=<meta>` and leaves the process loop, which kills `orq`. The Job Object of `orq` then kills the worker tree ([ADR 0009](../decisions/0009-owned-process-jobs.md)). When the header carries `asignacion` and `meta.json` does not already show that assignment closed by `orq` (`asignacion_id` matching `asignacion`, in any state except `cancelado` without `causa_fallo`), the plugin runs `<orq> registrar cierre --datos={"asignacion_id":<n>,"estado":"cancelado","causa_fallo":"infraestructura","duracion_s":<seconds>}` in `repo`, ignoring any failure of `orq`. An aborted step answers `orq lanzar: cancelado (meta <meta>)` with `usage: null` and does not throw.
- Each turn, including one resumed through SendMessage, reads the latest user message again. When it is not a valid header the subagent answers with the format error and launches nothing.

## Agent map row

The `AgentRow` label is `<provider> · <modelo> · <esfuerzo>`, without the effort when the header omits it. The plugin keeps it in `$.state` by `agentId`.
