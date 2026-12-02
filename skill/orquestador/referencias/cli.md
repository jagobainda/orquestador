# Lanzamiento y supervisión

## Comprobaciones de capacidad

`orq comprobar --orquestador <proveedor> --catalogo` ejecuta `--version` de cada CLI habilitado y, donde existe, consulta el catálogo de modelos sin generar turnos. Consulta además `--help` del CLI cuando cambie su versión. Contrastado: Claude Code 2.1.318, Codex CLI 0.166.0 (`model/list`: `gpt-6.1-sol`, `gpt-6-luna`, `gpt-6.1-terra`, `gpt-6-astra` y anteriores; esfuerzos hasta `ultra` en Sol y `max` en Luna) y Kimi Code 2.4.1 el 2026-11-05; Antigravity CLI (`agy`) 1.5.14 el 2026-11-21 (`agy models`: `gemini-4-neon`, `gemini-4-argon`, `gemini-4-hydrogen`, `gemini-3.8-flash`, `claude-opus-5-5`, `claude-sonnet-5-5`, `gemini-pro-orchestrator-*`, `gpt-oss-120b`; esfuerzos hasta `xhigh` en Neon y Hydrogen y hasta `high` en Argon, Flash y Claude). Los ejemplos no garantizan disponibilidad de un modelo en una cuenta.

Resuelve IDs completos mediante catálogo, configuración efectiva y metadatos de sesión, y declara los usados en `proveedores.json`. Evita inferir modelos a partir del nombre de un agente. No inventes un slug ni extrapoles versiones futuras.

## Adaptadores y supervisor

Los adaptadores del motor `orq` aíslan las diferencias por proveedor: disponibilidad, resolución de modelo y esfuerzo, argv del lanzamiento, solo lectura, cuota y catálogo. `orq comando` imprime el argv (o los parámetros de la herramienta nativa) sin ejecutar nada ni escribir archivos; `orq lanzar` lo ejecuta supervisado:

- argv fijo sin shell; modelo y esfuerzo validados contra la configuración; ejecutables limitados a los registrados por adaptador.
- En Windows los CLI de npm son shims `.CMD` que pasan por `cmd.exe`: se rechazan argumentos con `& | < > ^ % ! "`. Por eso Codex recibe `-c model_reasoning_effort=high` sin comillas: un valor que no es TOML se toma literal, y `config/read` del app-server confirma que resulta igual que la forma entrecomillada.
- El brief se envía por stdin como bytes UTF-8 desde `orq`, sin depender de la codificación de PowerShell 5.1.
- stdout/stderr van a archivos, no a pipes: un hijo huérfano no bloquea al supervisor. `meta.json` guarda PID, argv, inicio, fin, duración, código de salida, estado (`terminado`, `fallido`, `timeout`, `cancelado`) y si existe el informe esperado. Si recibe `--asignacion <id>`, registra el PID en el histórico al arrancar y actualiza el cierre al terminar (estado, `codigo_salida`, `duracion_s` y `causa_fallo` cuando es inequívoca: `cuota`, `permisos` o `infraestructura` por timeout); la evaluación de calidad se registra aparte.
- Los trabajadores Claude por CLI emiten `stream-json` y los de Codex, eventos `--json`; `orq lanzar` guarda en `meta.json` el ID de sesión o de hilo, con el que la aplicación muestra su transcripción en vivo.
- `--add-dir` (repetible en `orq comando`/`lanzar`) añade directorios adicionales legibles por el trabajador, por ejemplo registros de dependencias locales (`~/.cargo/registry/src`, cachés de paquetes o especificaciones externas). Úsalo solo con directorios necesarios.
- Deadline por rol (`timeouts_s`) o `--timeout`; al vencer o al pedir `orq cancelar --meta <meta.json>`, el supervisor termina solo su propio árbol (un Job de Windows propio, grupo de procesos en POSIX).
- Desde Git Bash, MSYS convierte argumentos que empiezan por `/` en rutas de Windows (`/usage` llegó como `C:/Program Files/Git/usage`). Esto también afecta a `orq.exe`: lanza `orq` y los CLI desde PowerShell, con argv directo o con `MSYS_NO_PATHCONV=1`.

Lanza `orq lanzar` con la capacidad background del harness cuando quieras seguir trabajando; el supervisor bloquea hasta terminar.

## Orquestador distinto de Claude

Si la sesión principal es Codex, Kimi, Antigravity u otro agente, la integración nativa `claude-agent` no está disponible (`solo_desde: claude`) y los trabajadores Claude se lanzan con `claude -p`. Los trabajadores Codex usan `codex exec` en cualquier caso. No supongas que el orquestador tiene herramientas de subagentes, background o Skill: comprueba cuáles expone y, si falta alguna, usa el supervisor, lee las skills como archivos o informa de la limitación.

Cuando el orquestador es **Antigravity**:

- Identifica tu modelo efectivo con `agy -p "/model" --output-format json` (o los metadatos de sesión) y pasa su ID base a `orq capacidad --orquestador antigravity/<modelo>` (por ejemplo `antigravity/gemini-4-neon` en lugar de `gemini-4-neon-high`), para que aplique `reserva_orquestador_pct` al presupuesto que realmente consumes (`antigravity-gemini`, `antigravity-argon` o `antigravity-3p`).
- Los subagentes nativos de Antigravity (`invoke_subagent`: `self`, `research`, `define_subagent`) solo admiten gamas gruesas (`inherit`, `flash_lite`, `flash`, `pro`) y no permiten fijar un slug exacto ni `--effort`. Para delegación controlada con modelo y esfuerzo verificados, usa `antigravity-cli` mediante `orq lanzar`.
- Si tu sesión de Antigravity corre con el terminal sandbox activado, las comprobaciones locales de `orq` (`validar`, `capacidad`, `seleccionar`, `registrar`, `validar-plan`, `stats`, `historial`) funcionan dentro del sandbox, mientras que `orq comprobar --catalogo`, `orq cuota` y `orq lanzar` necesitan red y acceso al directorio de configuración de cada CLI (p. ej. `~/.gemini/antigravity-cli`), por lo que requieren ejecutarse fuera del sandbox mediante la aprobación autorizada del harness (`BypassSandbox: true`). No eludas permisos ni escribas fuera de los cauces autorizados.

Los ejemplos de shell siguientes son recetas para un entorno que permite entrada/salida por shell. Si el harness exige herramientas de archivo específicas, úsalas para preparar briefs y logs y entrega el texto al proceso mediante su API de stdin. Usa rutas absolutas y parámetros del directorio de trabajo del lanzador. Los permisos deben corresponder a los autorizados para la sesión.

## Claude: Agent tool

Solo desde un orquestador Claude. Prefiere Agent cuando permita fijar el modelo y esfuerzo requeridos y acceder a las herramientas necesarias. Lee su esquema real: no envíes parámetros inventados. En la versión contrastada, `model` acepta los alias `opus`, `sonnet`, `haiku` y `fable` (campo `alias` de `proveedores.json`), y `effort` los valores `low` a `max`.

- En versiones compatibles, `model` de la invocación acepta alias y `effort` permite el override. Una definición de subagente puede usar ID completo o `model: inherit` y `effort: high`.
- `CLAUDE_CODE_EFFORT_LEVEL` puede prevalecer sobre la definición e invocación. Overrides de modelo y políticas también pueden cambiar la selección. Verifica el modelo/esfuerzo efectivo en metadatos o `/tasks`, cuando esté disponible.
- No elijas Explore/Haiku por costumbre: usa el modelo que indique la selección. Un nombre de rol no garantiza su modelo. Para revisión, un tipo de agente sin herramientas de edición reduce el riesgo, pero conserva Bash: su solo lectura es `parcial`, no forzada.
- Incluye explícitamente rutas de `always` y skills del proyecto. No presupongas que un subagente hereda todo el contexto ni todas las skills cargadas por el principal.
- Si el esquema no permite cumplir la selección, utiliza una definición compatible ya disponible o el CLI. No modifiques ajustes globales para todos los futuros agentes.

## Claude: CLI independiente

Receta POSIX, ejecutada con directorio de trabajo `<repo>`:

```bash
cat "$COMMON" "$TRACK" | claude -p \
  --model "$CLAUDE_MODEL" --effort high \
  --output-format json > "$RESULT" 2> "$LOG"
```

`$CLAUDE_MODEL` es el ID comprobado y el esfuerzo el que resuelve `proveedores.json` (`high` en Opus, máximo admitido en gamas inferiores). El JSON final no es el informe Markdown: exige al trabajador un informe en su ruta propia y conserva ambos. Para revisión por CLI, el adaptador añade `--permission-mode plan` (solo lectura `parcial`: no se ha comprobado que bloquee toda escritura en `-p`; prefiere el sandbox de Codex o Agent sin herramientas de edición).

En PowerShell 5.1, receta equivalente si se permite leer archivos desde shell:

```powershell
$brief = (Get-Content -LiteralPath $common -Raw -Encoding UTF8) + "`n`n" + (Get-Content -LiteralPath $track -Raw -Encoding UTF8)
$brief | claude -p --model $claudeModel --effort high --output-format json 1> $result 2> $log
```

En Windows comprueba UTF-8 de stdin y la codificación de las redirecciones antes de parsear; PowerShell 5.1 puede producir UTF-16 y usar otra codificación para pipes. Un supervisor puede escribir stdin y leer stdout en UTF-8 directamente.

Estas recetas muestran la invocación, no son por sí solas un supervisor en segundo plano. Usa la capacidad background del harness, un proceso supervisado o `claude --bg` si la versión instalada lo admite. Con el background nativo conserva el ID y usa sus comandos `logs`/`agents`/`stop` para seguirlo y cerrarlo. No lances un Claude anidado si el runtime lo prohíbe: usa Agent o comunica el bloqueo, sin borrar variables de protección para eludirlo.

Si la ejecución desatendida deniega una herramienta, trata el resultado como bloqueo de permisos y ajusta mediante los mecanismos autorizados. No confundas ese fallo con falta de cuota.

## Codex: trabajador

Receta POSIX para permisos de escritura en el workspace:

```bash
cat "$COMMON" "$TRACK" | codex exec \
  -m "$CODEX_MODEL" -c model_reasoning_effort=high \
  -s workspace-write -C "$REPO" --add-dir "$SCRATCH" \
  -o "$REPORT" - > "$LOG" 2>&1
```

PowerShell 5.1, bajo las mismas condiciones de herramientas de archivo:

```powershell
$brief = (Get-Content -LiteralPath $common -Raw -Encoding UTF8) + "`n`n" + (Get-Content -LiteralPath $track -Raw -Encoding UTF8)
$brief | codex exec -m $codexModel -c model_reasoning_effort=high -s workspace-write -C $repo --add-dir $scratch -o $report - 1> $log 2>&1
```

`$CODEX_MODEL` es el ID exacto resuelto y el esfuerzo el configurado (`high` en Sol, máximo admitido en Luna). `config/read` del app-server con el mismo `-c` muestra el valor efectivo. Añade solo directorios necesarios con `--add-dir`.

Limitaciones de `workspace-write`: el sandbox **no tiene acceso a red** (`red: false` en `proveedores.json`; descarga o instala dependencias antes en fase 0, o excluye tareas con `requiere_red: true`) y protege `.git` como solo lectura (no puede crear `.git/index.lock`, así que operaciones como `git rm` o `git add` fallan dentro del trabajador: hazlas desde el orquestador si hacen falta).

El flujo original utilizaba `--dangerously-bypass-approvals-and-sandbox`. Si ese es el modo autorizado del entorno, sustituye `-s workspace-write` por ese flag; no combines ambos ni conviertas un fallo de permisos en permiso para ampliarlos. El reparto de archivos sigue siendo obligatorio incluso sin sandbox.

Un supervisor debe conservar el identificador de trabajo o PID, cerrar stdin al terminar de enviar el brief, drenar stdout/stderr, observar código de salida y recoger el informe. No esperes bloqueado a la primera pista antes de lanzar una segunda independiente. Tampoco des por finalizada una pista solo porque ya existe `$REPORT`.

## Revisión independiente

```bash
cat "$REVIEW_BRIEF" | codex exec \
  -m "$CODEX_MODEL" -c model_reasoning_effort=high \
  -s read-only -C "$REPO" -o "$REVIEW_REPORT" - > "$REVIEW_LOG" 2>&1
```

El propio CLI guarda el último mensaje mediante `-o`; no pidas al revisor read-only que escriba un archivo. El brief identifica cambios de esta ejecución, criterios y contexto previo. Permite lectura del diff con Git aquí; la prohibición de Git corresponde a los escritores de pistas paralelas.

En la sesión original, `codex review --uncommitted` no se podía combinar con instrucciones propias. La ayuda de otras versiones puede mostrar un argumento `PROMPT` sin aclarar todas las incompatibilidades. Usa `exec -s read-only` para este flujo o confirma explícitamente la compatibilidad antes de cambiarlo.

## Procesos y capturas

- Toda tarea tiene ID, propietario de archivos y límites de tiempo acordes al encargo. No fijes 60 segundos para un agente de implementación: ese límite es para cada captura.
- POSIX: rodea cada ejecución de captura con `timeout 60s` (GNU, o equivalente disponible) y limpia en `finally`/`trap` el grupo de procesos creado para ella.
- Windows: `timeout.exe` solo espera; **no limita la duración de otro proceso**. Usa espera con deadline de 60 segundos en el supervisor y termina el árbol del PID propio, por ejemplo con `taskkill /PID <pid> /T /F` después de comprobar su pertenencia.
- `Stop-Process` sobre el padre o matar `chrome` por nombre no garantiza la limpieza correcta: puede dejar hijos o cerrar navegadores ajenos.
- Usa un perfil temporal de navegador por captura/pista. Cierra browser/context, dev server y streams, incluso al fallar. Conserva capturas y logs; borra solo previews y recursos temporales creados por la ejecución.
- Para reintentar o cambiar de proveedor, confirma primero que el escritor anterior y sus procesos han terminado y entrega al nuevo su informe parcial. No dupliques una tarea en varios CLI «por si acaso»; una comparación deliberada exige copias aisladas ([seleccion.md](seleccion.md)).

## Recursos de Kimi y Antigravity

Los perfiles de Kimi (`kimi-trabajador.md`, `kimi-revisor.md`) y los ajustes de Antigravity (`agy-trabajador.json`, `agy-revisor.json`) van dentro del motor `orq`, no en la skill. `orq lanzar` los escribe en la carpeta de datos, en `resources\<versión de orq>\kimi\` y `resources\<versión de orq>\antigravity\`, y pasa sus rutas absolutas al CLI; `orq comando` muestra esas mismas rutas sin escribirlas. Elige el perfil de solo lectura cuando el rol es `revision` o `exploracion` o se pasa `--solo-lectura`.

## Kimi Code

Lanzamiento verificado (2.4.1):

```text
KIMI_MODEL_THINKING_EFFORT=high  kimi -p "Lee el encargo completo en <brief> y ejecutalo." \
  -m kimi-code/k3.1-pro --output-format stream-json --add-dir <scratch> --agent-file <datos>/resources/<versión>/kimi/kimi-trabajador.md|kimi-revisor.md
```

`orq lanzar` lo hace por ti: combina los briefs en un archivo porque `-p` ignora stdin, fija el esfuerzo y `KIMI_DISABLE_CRON=1` por entorno, usa el perfil `kimi-trabajador.md` (sin `Agent`, `AgentSwarm` ni cron) para escribir y `kimi-revisor.md` (solo `Read`, `Glob`, `Grep`) para revisar o explorar, guarda el último mensaje como informe y añade a `meta.json` los metadatos efectivos de la sesión. `-p` no admite `--plan`, `--auto` ni `--yolo` y siempre trabaja sin confirmaciones. Al revisor Kimi, que no tiene shell, déjale el diff en un archivo del scratchpad. Detalle y limitaciones: [proveedores.md](proveedores.md).

## Antigravity CLI

Lanzamiento verificado (`agy` 1.5.14, 2026-11-21), ejecutado con directorio de trabajo `<repo>`:

```text
agy --input-format stream-json --output-format stream-json \
  --model gemini-4-neon --effort high \
  --mode accept-edits --sandbox --settings <datos>/resources/<versión>/antigravity/agy-trabajador.json \
  --disable-slash-commands --add-dir <scratch>
```

Revisión o exploración de solo lectura forzada:

```text
agy --input-format stream-json --output-format stream-json \
  --model gemini-4-argon --effort high \
  --settings <datos>/resources/<versión>/antigravity/agy-revisor.json \
  --disable-slash-commands --add-dir <scratch>
```

`orq lanzar` lo gestiona automáticamente:

- Envía el brief combinado por stdin en UTF-8 como una línea NDJSON `{"event":"user","message":{"content":"..."}}` y cierra stdin al terminar de escribirlo. Sin límite práctico de longitud ni escapes de shell.
- Usa el slug **base** (`gemini-4-neon`, `gemini-4-argon`, `gemini-4-hydrogen`, `gemini-3.8-flash`, `claude-opus-5-5`, `claude-sonnet-5-5`) junto a `--effort <nivel>`: pasar un slug con sufijo de esfuerzo (`gemini-4-neon-high`) junto a un `--effort` distinto da error de conflicto, y pedir un esfuerzo no admitido por el modelo falla con código 1 sin rebaja silenciosa.
- `--settings` aplica ajustes **solo para esa sesión sin guardarlos** en `settings.json`:
  - `agy-trabajador.json`: `accept-edits`, `proceed-in-sandbox`, `enableTerminalSandbox: true`, `artifactReviewPolicy: "always-proceed"`, `disableSlashCommands: true` y `useG1Credits: false` (impide gastar créditos extra de pago al agotarse la cuota). No se fuerza `--mode auto` porque algunas cuentas lo rechazan y degradan a `default`.
  - `agy-revisor.json`: `permissions.deny` sobre `write_file(*)`, `command(*)`, `read_url(*)`, `execute_url(*)` y `mcp(*)`. En Antigravity `Deny > Ask > Allow`, de modo que bloquea escritura y shell incluso frente a reglas globales del usuario. Como no tiene shell, deja el diff en un archivo del scratchpad (incluido con `--add-dir`). No se combina con `--mode plan` porque `--disable-slash-commands` anula `--mode plan` con aviso.
- En solo lectura, `orq lanzar` extrae `result.response` del evento `result` y lo guarda como informe; también vuelca conversación, modelo, modo de permisos, estado y tokens a `meta.json`. Si una sesión termina con código 0 pero `response` vacío y `denied_actions` no vacío, o con un error de permisos/cuota (`Individual quota reached…`), el adaptador la reclasifica como `fallido` con causa `permisos` o `cuota` (exit 1).
- El adaptador añade siempre `~/.claude/skills` con `--add-dir` (junto al `scratch` y a los `--add-dir` adicionales), porque en modo headless `agy` aborta al primer `read_file` denegado fuera del workspace. Cuando una pista necesite consultar fuentes de dependencias locales (p. ej. `~/.cargo/registry/src`, `node_modules` externos o cachés de crates/SDK), pásalos explícitamente con `--add-dir`.
- El sandbox de terminal de `agy` (`enableTerminalSandbox: true`) **no deja escribir a los comandos** ni en el repositorio ni en los `--add-dir`, y no tiene red (`escritura_comandos: false`, `red: false` en `proveedores.json`), aunque las herramientas de archivo (`write_file`/`edit_file`) sí pueden escribir. Por eso `seleccionar` excluye Antigravity para tareas de `integracion`, `requiere_build`, `requiere_escritura_comandos` o `requiere_red`, salvo que el usuario autorice lanzar sin sandbox (`orq seleccionar --sin-sandbox-autorizado`). Alternativa sin esa autorización: que el trabajador escriba con sandbox y que el orquestador u otro trabajador barato con comandos ejecute build/tests y le devuelva los errores.
- Si el modo autorizado del entorno requiere omitir aprobaciones y sandbox (`--sin-sandbox-autorizado`), el adaptador sustituye `--mode accept-edits --sandbox --settings` por `--dangerously-skip-permissions` (nunca en solo lectura). Detalle y limitaciones: [proveedores.md](proveedores.md).

Fuentes: https://code.claude.com/docs/en/sub-agents · https://code.claude.com/docs/en/cli-reference · https://developers.openai.com/codex/non-interactive-mode · https://moonshotai.github.io/kimi-code/ · https://antigravity.google/docs/cli/headless · https://antigravity.google/docs/cli/reference · https://antigravity.google/docs/permissions
