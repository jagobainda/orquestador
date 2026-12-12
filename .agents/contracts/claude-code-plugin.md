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

A first line that is not a JSON object, an unknown key, a wrong type or no brief at all, neither `briefs` nor a track block, launches nothing. The subagent answers with a Spanish error text that starts with `orquestador: `.

Header strings, including list items, reject C0 and C1 controls (U+0000–U+001F and U+007F–U+009F), U+200E, U+200F, U+202A–U+202E and U+2066–U+2069. The subagent answers with `orquestador: cabecera no válida: …`.

## Launch

The plugin spawns `orq` without a shell, in `repo` as the working directory, and always writes options as `--key=value` so a value can never be read as an option:

```text
<orq> lanzar --sin-sandbox-autorizado --orquestador=claude --proveedor=<p> --modelo=<m> --rol=<r> --repo=<repo> --meta=<meta> --salida=<salida> [--scratch=<s>] [--add-dir=<d>]* [--brief=<b>]* [--brief=-] [--asignacion=<n>] [--timeout=<n>] [--solo-lectura] --progreso
```

`<orq>` is the plugin's `orqPath` option from `userConfig`, `orq` by default.

## Output

- While the worker runs, each stderr line of `orq lanzar --progreso` is shown live in the subagent as a `thinking` chunk. Thinking chunks never reach the orchestrator. Progress lines read `asistente: <text>` or `herramienta: <name>[: <summary>]`, at most 1000 characters of text and 200 of name and summary, as the [CLI contract](orq-cli.md#launch-progress) specifies. Before launching, one more `thinking` chunk shows the argv.
- At the end, the subagent answers with one text block ending in `orq lanzar: <state> (código <n>, <d> s de <t> s, meta <path>)`, where `<t>` is the meta's `timeout_s`. Without a numeric `timeout_s` it ends in `orq lanzar: <state> (código <n>, <d> s, meta <path>)`. The plugin reads `salida` only when `orq` exits with a code other than 2 and stdout contains a meta JSON object with a string `estado`. When the file is readable, its content precedes the status line.
- For code 2 or missing meta, the status line is preceded by at most the last 20 stderr lines starting with `error: ` or `aviso: `. Stderr progress is only shown as `thinking`. A process start failure includes the reason in the status line.
- The subagent emits no `tool` chunks. `usage` is `null` in the `stop` chunk and in the turn result.

## Cancellation and resume

- When the dispatch is aborted through `next.signal`, the plugin runs `<orq> cancelar --meta=<meta>` and leaves the process loop, which kills `orq`. The Job Object of `orq` then kills the worker tree ([ADR 0009](../decisions/0009-owned-process-jobs.md)). The engine ends `orq` as soon as the dispatch aborts, so `orq` may write `cancelado` to the meta and still leave the assignment `lanzado`: the orchestrator closes it as `cancelado` with `orq registrar cierre`. An aborted step answers `orq lanzar: cancelado (meta <meta>)` and does not throw.
- Each turn, including one resumed through SendMessage, reads the latest user message again. When it is not a valid header the subagent answers with the format error and launches nothing.

## Agent map row

The `AgentRow` label is `<provider> · <modelo> · <esfuerzo>`, without the effort when the header omits it. The plugin keeps it in `$.state` by `agentId`.
