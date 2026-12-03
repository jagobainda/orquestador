# Questions and permissions contract

H1 confirmed Claude stdio for v1. The UI sees host-neutral cards in the authenticated root conversation. A child-origin permission may show source attribution on its card. The response still goes to the orchestrator's permission broker. There is no worker interaction endpoint.

Hosted Claude requests `bypassPermissions`. The broker handles native questions and any permissions the CLI still requires, including explicit `ask` rules, protected paths or requests after a policy disables bypass. The host checks and reports the [effective permission mode](orchestrator-host.md#hosted-claude-in-v1).

```text
Interaction = Question | Permission
Question = {kind:"question", id:uuid, sourceAgentId:string|null, createdAt:timestamp,
            questions:[{id:string, title:string, prompt:string, multiSelect:boolean,
                        options:[{id:string,label:string,description:string}], allowFreeText:boolean}]}
Permission = {kind:"permission", id:uuid, sourceAgentId:string|null, createdAt:timestamp,
              tool:string, inputSummary:string, rememberRules:RememberRule[]}
RememberRule = {toolName:string, ruleContent:string|null}
QuestionAnswer = {kind:"question", answers:[{questionId, optionIds:string[]} | {questionId, text:string}]}
QuestionDismissal = {kind:"question", dismiss:true}
PermissionAnswer = {kind:"permission", decision:"allow"|"deny", remember:boolean}
Answer = QuestionAnswer | QuestionDismissal | PermissionAnswer
```

Question payloads contain one to four questions, each with two to four options. The client may offer `Otro` as free text when allowed. Submit exactly one answer per question with either text or selected IDs. Single-select accepts one ID. Multi-select accepts one or more distinct IDs and preserves request order when deriving provider labels. Bound nonblank free text to 4,000 Unicode characters. Repeated question text would make the native answer ambiguous, so reject such a malformed upstream request before publishing it. Dismissal is explicit and applies to the whole request.

Permission cards show the tool and `inputSummary`, the complete tool input as compact JSON without redaction or truncation, so the user approves exactly what the card shows. A request whose input exceeds 256 KiB opens no card and is denied with a short Spanish message. Cards offer allow, deny and an optional session-only remember checkbox, shown only when `rememberRules` is not empty. The card lists every rule beside the checkbox in `font-mono`, as `toolName(ruleContent)` or `toolName` alone when `ruleContent` is null. Remember requires allow and a non-empty `rememberRules`. The [Claude stdio mapping](#claude-stdio-mapping) fixes which suggestions qualify. Never grant a broader directory rule as a side effect of remembering a tool. Never write provider settings from the application.

Examples:

```json
{"kind":"question","answers":[{"questionId":"q1","optionIds":["option-blue"]},{"questionId":"q2","text":"Una carpeta temporal"}]}
```

```json
{"kind":"permission","decision":"allow","remember":true}
```

Each run maps opaque interaction IDs to its own pending host requests in memory. Publish promptly, including `awaiting_input`, and show each run's pending count across reconnect or a hidden Tauri window from `pendingInteractions` in [`GET /active-runs`](http-ws-api.md#http-endpoints). A successful answer consumes the request exactly once. The host reserves its outgoing capacity before consuming the request and enqueues the reply under the lock that closes and withdraws requests, so an accepted answer reaches the CLI before stdin closes and a concurrent close or withdrawal makes the answer stale. Duplicate or stale answers return 409 `interaction_stale`. On provider withdrawal, stop, process exit or backend restart, close the card and reject subsequent responses. Closure outcomes are `answered`, `withdrawn` or `expired`. A disconnected browser leaves pending requests visible on reconnect. No UI timeout applies while the session is healthy.

## Claude stdio mapping

The CLI emits a `control_request` with `request_id` and `request.subtype:"can_use_tool"`. Match `tool_name:"AskUserQuestion"` to a Question and use `request.input.questions`. Store the original input privately. Translate other tools to Permission, using `agent_id` only for confirmed attribution. A user answer uses the original question text and original labels, rather than UI IDs, in `updatedInput.answers`. Use a label for single-select, comma-separated labels in original option order for multi-select, and the typed text for a free answer. Use the supported array shape when a selected label itself contains a comma. Deny or dismiss with a short Spanish message. Send allowed tool input unchanged. An unsupported inbound control request receives a protocol error or a denial as its subtype allows.

```json
{"type":"control_response","response":{"subtype":"success","request_id":"permission-1","response":{"behavior":"allow","updatedInput":{"questions":[{"header":"Color","question":"¿Qué color?","options":[{"label":"Azul","description":"Frío"},{"label":"Rojo","description":"Cálido"}],"multiSelect":false}],"answers":{"¿Qué color?":"Azul"}}}}}
```

Remembering follows these rules:

1. If the request has `suppress_always_allow_rule: true`, `rememberRules` is empty.
2. Otherwise keep only `permission_suggestions` entries with `type: "addRules"` and `behavior: "allow"` whose `rules` is a non-empty array of `{toolName, ruleContent?}` objects without other keys. Drop `addDirectories`, every other type and every entry whose rules do not have that shape. `rememberRules` is the concatenation of the kept entries' rules, so the card shows exactly the rules that remembering sends.
3. On allow with `remember: true`, send the kept entries in `updatedPermissions` and always rewrite each `destination` to `"session"`. The app never sends `localSettings`, `userSettings` or `projectSettings`.

H1 observed `addRules` suggestions with `destination: "localSettings"`, so the rewrite applies to ordinary requests.

`control_cancel_request` withdraws the matching card. The CLI echoes the app's responses, which never initiate a new interaction ([correlation rule](orchestrator-host.md#hosted-claude-in-v1)). Read-only and pre-approved tools can proceed without a card. Runtime control records and original input remain private. Synthetic fixtures cover unverified cancellation and remember cases.
