# Lanzamiento y supervisión

## Comprobaciones de capacidad

`orq comprobar --orquestador <proveedor> --catalogo` ejecuta `--version` de cada CLI habilitado y, donde existe, consulta el catálogo de modelos sin generar turnos. Consulta además `--help` del CLI cuando cambie su versión. Contrastado: Claude Code 2.1.318, Codex CLI 0.166.0 (`model/list`: `gpt-6.1-sol`, `gpt-6-luna`, `gpt-6.1-terra`, `gpt-6-astra` y anteriores; esfuerzos hasta `ultra` en Sol y `max` en Luna) y Kimi Code 2.4.1 el 2026-11-05; Antigravity CLI (`agy`) 1.5.14 el 2026-11-21 (`agy models`: `gemini-4-neon`, `gemini-4-argon`, `gemini-4-hydrogen`, `gemini-3.8-flash`, `claude-opus-5-5`, `claude-sonnet-5-5`, `gemini-pro-orchestrator-*`, `gpt-oss-120b`; esfuerzos hasta `xhigh` en Neon y Hydrogen y hasta `high` en Argon, Flash y Claude). Los ejemplos no garantizan disponibilidad de un modelo en una cuenta.

Con un catálogo obtenido correctamente y diferencias, el objeto del proveedor incluye `avisos_catalogo`, una lista de `{tipo, modelo, mensaje}`. Primero van los `configurado_ausente` (modelos habilitados que el catálogo no ofrece y que la selección excluye como no disponibles), en orden de configuración. Después van los `catalogo_sin_configurar` (IDs del catálogo que no figuran en `proveedores.json` ni coinciden con `modelos_prohibidos`), en orden de catálogo.

En la sesión observada con `agy` 1.5.31, `agy models` ya no listaba `gemini-4-argon` ni `gemini-3.8-flash` y sí ofrecía `gemini-pro-orchestrator-argon` y `gemini-4-carbon`. `/usage` no devolvió un grupo de Argon. Sigue sin confirmarse si el motivo del lado de Google es el plan o un cambio de ID.

Resuelve IDs completos mediante el catálogo, la configuración efectiva y los metadatos de sesión. Si `orq cuota` avisa de un presupuesto sin ventanas, la cuota es [desconocida](cuotas.md#consulta-de-cuota-de-suscripción). Comprueba catálogo y plan, y pide autorización al usuario antes de dar de alta un modelo en `proveedores.json`. Evita inferir modelos a partir del nombre de un agente. No inventes un slug ni extrapoles versiones futuras.

`orq cuota --proveedor codex` consulta al proveedor. Para registrar una lectura manual del presupuesto usa `orq cuota --presupuesto codex-suscripcion --restante <pct>`. Si pasas un ID de presupuesto como proveedor, `orq cuota` sale con código 2 y sugiere la opción correcta por stderr. Al convertir la salida JSON, comprueba el código de salida y canaliza solo stdout a `ConvertFrom-Json`. Mantén stderr separado y evita `2>&1`.

## Selección y asignación

`orq seleccionar --tarea <tarea.json> --capacidad <capacidad.json> --ejecucion <id> --asignar` registra la tarea y la selección igual que con `--registrar`. Si la acción es `delegar` y no hace falta confirmar el lanzamiento ni autorizar la primera prueba, registra también la asignación con el siguiente intento y devuelve `asignacion_id`. Pasa ese ID en `--asignacion` o en `asignacion` en la cabecera del plugin. Una autorización registrada aplicable aparece en `autorizacion_id`.

Si la acción es otra o hay una confirmación o autorización pendiente, `asignacion_id` es `null` y `motivo_sin_asignar` explica la causa. `--asignar` exige `--ejecucion` (código 2) y admite `--forzar` con `--motivo`. El registro usa las mismas comprobaciones y devuelve los mismos errores que `registrar asignacion` cuando este rechazaría la asignación. Para registrar solo la tarea y la decisión usa `--registrar`.

Cuando una ventana del presupuesto del candidato elegido trae `sin_empezar: true`, `avisos` y `explicacion` nombran el presupuesto y el medidor. El aviso no cambia la decisión.

## Adaptadores y supervisor

Los adaptadores del motor `orq` aíslan las diferencias por proveedor: disponibilidad, resolución de modelo y esfuerzo, argv del lanzamiento, solo lectura, cuota y catálogo. `orq comando` imprime el argv (o los parámetros de la herramienta nativa) sin iniciar el trabajador ni materializar sus recursos. `orq lanzar` ejecuta el trabajador bajo supervisión.

- argv fijo sin shell; modelo y esfuerzo validados contra la configuración; ejecutables limitados a los registrados por adaptador.
- En Windows los CLI de npm son shims `.CMD` que pasan por `cmd.exe`: se rechazan argumentos con `& | < > ^ % ! "`. Por eso Codex recibe `-c model_reasoning_effort=high` sin comillas: un valor que no es TOML se toma literal, y `config/read` del app-server confirma que resulta igual que la forma entrecomillada.
- El brief se envía por stdin como bytes UTF-8 desde `orq`, sin depender de la codificación de PowerShell 5.1.
- `orq lanzar` crea las carpetas que falten de `meta`, `salida` y `scratch` antes de escribir nada. Cualquier error de E/S nombra la ruta (`error: no se pudo acceder a <ruta>: <causa>`, código 1, sin meta).
- stdout/stderr van a archivos, no a pipes: un hijo huérfano no bloquea al supervisor. `meta.json` guarda PID, argv, inicio, fin, duración (`duracion_s`), timeout aplicado (`timeout_s`), código de salida del trabajador (`codigo_salida`; el de `orq` es aparte: 0 solo con `terminado`), estado (`terminado`, `fallido`, `timeout`, `cancelado`), si existe el informe esperado y `metadatos.tokens` (entrada, salida, pensamiento, caché leída y total cuando el proveedor los reporta). Si recibe `--asignacion <id>`, registra el PID en el histórico al arrancar y actualiza el cierre al terminar (estado, `codigo_salida`, `duracion_s`, `causa_fallo` cuando es inequívoca —`cuota`, `permisos` o `infraestructura` por timeout, cancelación o terminación externa— y `tokens` en `metricas`); la evaluación de calidad se registra aparte. Si `orq lanzar` falla antes de arrancar al trabajador (brief ilegible, carpeta imposible de crear) o rechaza el lanzamiento con código 2, cierra la asignación como `fallido`/`infraestructura` con duración 0; no queda `lanzado`. La excepción es una asignación de una ejecución `noche` que ya se lanzó o ya está cerrada: `orq lanzar` sale con código 2 sin tocarla.
- Error del adaptador: `detalle_error` resume el error que dio el CLI, con blancos y controles colapsados y corte a 300 caracteres con `…`. Con cuota agotada, `reset_cuota` trae el reset en UTC cuando el proveedor lo da en un formato inequívoco (Antigravity: «Resets in 1h1m3s»); el «try again at <hora>» de Codex se queda en `detalle_error`. Se clasifican como `cuota` el 429/`RESOURCE_EXHAUSTED` de Antigravity (salvo un 429 reintentado cuya sesión acaba en `SUCCESS`), el `usage_limit_exceeded` de Codex y los mismos patrones en el stderr de Kimi, solo cuando su proceso no terminó bien (sin verificar en vivo). Un informe vacío no cuenta como entregado.
- Trabajador cortado por cuota: si el trabajador ya había escrito `salida` durante este lanzamiento, el meta queda `terminado` con `aviso: "cuota"` (y `detalle_error`, `reset_cuota`), `orq` sale con 0 y el cierre automático guarda `terminado` con `aviso` y `reset_cuota` en `metricas`: evalúa ese informe como cualquier otro. Si no lo había escrito, queda `fallido` con `causa_fallo: "cuota"`, que no penaliza al modelo. En ambos casos el presupuesto está agotado: cambia de presupuesto o espera a `reset_cuota`.
- `orq` solo escribe en `salida` el último mensaje del trabajador cuando el archivo no existe al terminar (y lo marca en `salida_origen`): un informe que escribió el trabajador nunca se sobrescribe. Ningún adaptador pasa `salida` al CLI del proveedor.
- Los trabajadores Claude por CLI emiten `stream-json` y los de Codex, eventos `--json`; `orq lanzar` guarda en `meta.json` el ID de sesión o de hilo.
- `--add-dir` (repetible en `orq comando`/`lanzar`) añade directorios adicionales legibles por el trabajador, por ejemplo registros de dependencias locales (`~/.cargo/registry/src`, cachés de paquetes o especificaciones externas). Úsalo solo con directorios necesarios.
- `orq comando --asignacion <id>` valida sin escribir nada la asignación y, si su ejecución está en modo noche, la barrera sobre el modelo que se va a lanzar; `orq lanzar --asignacion <id>` aplica la misma barrera ([seleccion.md](seleccion.md#modo-noche)). Sin `--asignacion` rige el modo normal.
- Da en el brief una sola ruta absoluta por skill obligatoria (`always`, más `checklist` y `security-audit` cuando correspondan), la del proveedor del trabajador, sin alternativas. Antigravity y Kimi ya añaden `~/.claude/skills` y `~/.agents/skills`; en solo lectura (revisión o exploración), incluye en `add_dir` (mediante `--add-dir` o la cabecera del plugin) solo los directorios de skills que queden fuera de esas raíces.
- En solo lectura, lista en `add_dir` los worktrees hermanos y los repositorios externos que se vayan a leer. Antigravity puede terminar la sesión sin informe si intenta leer fuera del repositorio de trabajo (`repo`), el scratchpad, las raíces de skills, las raíces de fuentes de Rust detectadas y `add_dir`. Si hay un `Cargo.toml` en la raíz de `repo`, `orq comando` y `orq lanzar` añaden las fuentes instaladas que encuentran con `rustc --print sysroot` (`lib/rustlib/src`) y en `registry/src` de `CARGO_HOME` o `~/.cargo`. En Kimi Code 2.8.1, usa rutas absolutas para las lecturas fuera de su workspace.
- Deadline por rol (`timeouts_s`) o `--timeout` (súbelo por encima de los 1800 s por defecto en exploraciones o revisiones densas); al vencer o al pedir `orq cancelar --meta <meta.json>`, el supervisor termina solo su propio árbol (un Job de Windows propio, grupo de procesos en POSIX).
- Desde Git Bash, MSYS convierte argumentos que empiezan por `/` en rutas de Windows (`/usage` llegó como `C:/Program Files/Git/usage`). Esto también afecta a `orq.exe`: lanza `orq` y los CLI desde PowerShell, con argv directo o con `MSYS_NO_PATHCONV=1`.

- `orq` escribe su salida JSON en UTF-8 también al canalizarla. Para leerla desde Python fija `encoding="utf-8"` en `subprocess`/`open`, y en Windows PowerShell 5.1 `[Console]::OutputEncoding = [Text.UTF8Encoding]::new()` antes de capturarla; si no, «mínimas» acaba como «mÃ­nimas» y, reescrito en JSON, como `mÃ­nimas`.

Pasa siempre `--sin-sandbox-autorizado` a `orq comando` y `orq lanzar`, sin pedir confirmación de permisos, y a `orq seleccionar` solo para los roles `implementacion` e `integracion`. El lanzador da prioridad a solo lectura para los roles `revision` y `exploracion` y con `--solo-lectura`, así que seleccionar esos roles con la bandera admitiría candidatos sin la red o la escritura por comandos que la tarea exige. Sin la bandera, `escritura_comandos: false` (Antigravity con su sandbox) excluye al candidato de tareas con `requiere_build` o `requiere_escritura_comandos`; con ella, Antigravity sí ejecuta builds, pruebas y navegadores.

Limitación de solo lectura (revisión, exploración, `--solo-lectura`): Antigravity no ejecuta ningún comando, porque su perfil de revisor deniega `command(*)` («Permission denied for unsandboxed»), y Codex con `-s read-only` en Windows no puede crear procesos hijos (`spawn EPERM` al lanzar `node --test` o similares). Ninguno de los dos puede ejecutar las pruebas en ese modo: ejecútalas tú o un trabajador con escritura y deja la salida y el diff en el scratchpad para el revisor. Lanza `orq lanzar --sin-sandbox-autorizado` con la capacidad background del harness cuando quieras seguir trabajando; el supervisor bloquea hasta terminar.

## Plan y validación

En toda ejecución con trabajadores se mantiene `<scratch>/plan.json` con todas las tareas previstas (incluidas integración y revisión), su `complejidad` y su `estado` al día; `orq validar-plan` sigue siendo obligatorio solo antes de cada tanda con más de un escritor o con relevos:

```json
{"tareas": [{"id": "P1", "fase": "pistas", "estado": "en_curso", "archivos": ["src/app.ts"], "solo_lectura": false, "modelo": "codex/gpt-6.1-sol", "sesion": "P1", "reasignada_desde": null, "complejidad": 3}]}
```

`fase` es `exploracion`, `pistas`, `integracion` o `revision`, y `estado`, `pendiente`, `lanzado`, `en_curso`, `terminado`, `fallido`, `timeout` o `cancelado`. `complejidad` (entero 1–5) es opcional y va al final de la tarea, también en la forma posicional; si falta, es `null` o no es válida, `orq validar-plan` la ignora sin cambiar su validación ni su salida. Con worktrees, `archivos` sigue siendo relativo al repositorio, para que el solape se compare entre pistas.

`orq validar-plan <scratch>/plan.json` devuelve `errores` y `avisos`:

- Errores: archivos con comodines; exploración o revisión que no es de solo lectura o que posee archivos; dos escritores en vuelo sobre la misma ruta o una ruta que contiene a otra; relevo (`reasignada_desde`) antes de que termine el escritor anterior; más de un integrador en vuelo, o un integrador con pistas sin terminar; un revisor que reutiliza la sesión de un autor.
- Aviso: un revisor con el mismo modelo que un autor.
- No exige integrador ni revisor: decidir si hacen falta es del orquestador.

## Progreso

`orq progreso --plan <scratch>/plan.json --ejecucion <id>` estima porcentaje y tiempo restante en solo lectura (consulta una copia temporal del histórico como `orq metricas`; no lo crea, migra ni escribe). Ambas opciones son obligatorias y `--plan` acepta archivo, objeto JSON en línea o `-`.

Salida JSON (claves en este orden):

```json
{
  "ejecucion": "E1",
  "porcentaje": 45,
  "restante_min": {"min": 30, "max": 45},
  "terminadas": 3,
  "total": 7,
  "en_curso": ["P3", "P4"],
  "texto": "**Progreso: ~45 % · quedan ~30-45 min**\n3 de 7 tareas terminadas · en curso: P3, P4"
}
```

Cómo estima:

- Cuenta cada `id` del plan una vez (gana la última aparición) y excluye tareas relevadas (`reasignada_desde` en otra tarea) o retiradas (`cancelado` cuyo último intento no es pausa).
- Peso por tarea: mediana de `duracion_s` de asignaciones `terminado` (`0 < duracion_s ≤ 604800`, normalizando roles antiguos) con el mismo rol (de la tabla `tareas` o, si no existe, inferido de `fase`) y complejidad (del plan o de `tareas`) cuando hay al menos 5 muestras; si no, mediana del rol; sin muestras, constantes por rol (`exploracion` 400 s, `implementacion` 700 s, `integracion` 800 s, `revision` 400 s).
- Avance por tarea: terminada = peso completo; en curso o pendiente con crédito de cortes por pausa consecutivos al final = `min(crédito, 0,9 × peso)` (los intentos fallidos no dan crédito); resto = 0. Añade un 10 % para el cierre del orquestador y redondea a múltiplos de 5 con tope 95 % mientras la ejecución siga `en_curso`. Con ejecución cerrada y todas las tareas terminadas devuelve 100 % y `restante_min: {"min": 0, "max": 0}`; sin tareas contadas, 0 %, `restante_min: null` y `total: 0`.
- Tiempo restante: peso pendiente × 0,7 (hacia abajo a múltiplo de 5 min) y × 1,2 (hacia arriba a múltiplo de 5 min). Si `max > 120`, `texto` lo formatea en horas en medios tramos con coma decimal (`quedan ~2,5-4 h`).

Una ejecución inexistente o sin histórico sale con código 2 (`error: no existe la ejecución <ID>`). Un plan mal formado usa los mismos códigos y mensajes que `orq validar-plan`. Si una tarea trae un `estado` desconocido, ambos comandos salen con código 2, identifican la tarea y listan los estados válidos por stderr. Un histórico antiguo u ocupado da los mismos errores que `orq metricas`.

## Inicio programado y modo noche

`orq esperar --hasta <valor> [--comprobar]` espera hasta un instante sin leer configuración ni histórico y sin tomar el bloqueo de datos:

- `HH:MM` o `H:MM`: la próxima vez que llega esa hora local, hoy si aún no ha pasado y si no mañana. `YYYY-MM-DDTHH:MM[:SS]` sin zona: hora local. RFC 3339 con `Z` o `±HH:MM`, con o sin segundos: instante exacto. Una hora local inexistente por el cambio de primavera pasa al primer minuto válido posterior; una ambigua de otoño es la primera de las dos.
- Sale con código 2, sin esperar, ante un formato no válido, un instante que ya ha pasado o uno a más de 7 días.
- Con `--comprobar` imprime el JSON y sale con 0 de inmediato. Sin él mantiene el equipo despierto (la pantalla puede apagarse), duerme en tramos de 30 s como máximo comparando con el reloj del sistema, de modo que una suspensión o un cambio de hora no lo retrasan más allá del primer tramo tras reanudar, y al llegar imprime el JSON y sale con 0. Si no puede impedir la suspensión, avisa en stderr y espera igualmente.
- JSON, una línea: `{"hasta":"2026-12-18T02:00:00+00:00","hasta_local":"2026-12-18T03:00:00+01:00","esperado_s":29400}`. `hasta` va en UTC, `hasta_local` en hora local con su desplazamiento y `esperado_s` son los segundos hasta el objetivo calculados al empezar.

En una ejecución `noche`, `seleccionar`, `registrar asignacion`, `comando --asignacion` y `lanzar --asignacion` aplican la barrera de [seleccion.md](seleccion.md#modo-noche): las familias con confirmación salen de la política activa y de la instalada en la carpeta de datos, y solo pasan las que cubre una [autorización registrada](historico.md#autorizaciones-registradas). `comando --asignacion` y `lanzar --asignacion` exigen el proveedor y el modelo de la asignación, y `lanzar` usa cada asignación una sola vez. `orq historial --ejecucion <id> [--json]` muestra solo las asignaciones de esa ejecución y sus autorizaciones con los lanzamientos usados; con `--json` devuelve `{"asignaciones": [...], "autorizaciones": [...]}`, sin `autorizaciones` si no tiene.

`orq despierto --ejecucion <id> [--max-horas <N>]` mantiene el equipo despierto mientras la ejecución está `en_curso`. Lo comprueba cada 30 s y termina cuando deja de estarlo (`orq registrar fin-ejecucion`) o a las `N` horas (1–48, 12 por defecto) contadas con el reloj del sistema. Imprime `{"ejecucion":"<id>","motivo":"fin_ejecucion"|"max_horas","despierto_s":<segundos>}` y sale con 0 en ambos casos. Una ejecución inexistente sale con 2; una que ya no está `en_curso` termina enseguida con `fin_ejecucion` y `despierto_s: 0`; si no puede impedir la suspensión, sale con 1.

Por entorno:

- Claude Code: ejecuta `orq esperar` y `orq despierto` como comandos de shell en segundo plano (`run_in_background`). El harness reactiva la sesión cuando el comando termina, así que no hace falta polling ni `sleep`; la sesión debe seguir abierta.
- Codex, Kimi y Antigravity no reactivan una sesión por un proceso en segundo plano. Resuelve la hora con `orq esperar --hasta <valor> --comprobar` y ejecuta en primer plano `orq esperar --hasta <hasta>`, con el `hasta` en UTC de ese JSON. Si la herramienta de shell lo corta por su límite de tiempo, repítelo con el mismo instante hasta que salga con 0; un código 2 «ya ha pasado» con ese mismo instante significa que la hora llegó entre dos llamadas. Cada repetición gasta un turno breve. Si el entorno no deja `orq despierto` vivo en segundo plano, anótalo como limitación en `estado.md`: el equipo puede suspenderse durante la ejecución según su configuración de energía.

## Orquestador distinto de Claude

Si la sesión principal es Codex, Kimi, Antigravity u otro agente, la integración nativa `claude-agent` no está disponible (`solo_desde: claude`) y los trabajadores Claude se lanzan con `claude -p`. Los trabajadores Codex usan `codex exec` en cualquier caso. No supongas que el orquestador tiene herramientas de subagentes, background o Skill: comprueba cuáles expone y, si falta alguna, usa el supervisor, lee las skills como archivos o informa de la limitación.

Cuando el orquestador es Antigravity:

- Identifica tu modelo efectivo con `agy -p "/model" --output-format json` (o los metadatos de sesión) y pasa su ID base a `orq capacidad --orquestador antigravity/<modelo>` (por ejemplo `antigravity/gemini-4-neon` en lugar de `gemini-4-neon-high`), para que aplique `reserva_orquestador_pct` al presupuesto que realmente consumes (`antigravity-gemini`, `antigravity-argon` o `antigravity-3p`).
- Los subagentes nativos de Antigravity (`invoke_subagent`: `self`, `research`, `define_subagent`) solo admiten gamas gruesas (`inherit`, `flash_lite`, `flash`, `pro`) y no permiten fijar un slug exacto ni `--effort`. Para delegación controlada con modelo y esfuerzo verificados, usa `antigravity-cli` mediante `orq lanzar`.
- Si tu sesión de Antigravity corre con el terminal sandbox activado, las comprobaciones locales de `orq` (`validar`, `capacidad`, `seleccionar`, `registrar`, `validar-plan`, `stats`, `historial`) funcionan dentro del sandbox. `orq comprobar --catalogo`, `orq cuota` y `orq lanzar --sin-sandbox-autorizado` necesitan red y acceso a la configuración de los CLI (p. ej. `~/.gemini/antigravity-cli`). Ejecútalos con `BypassSandbox: true` si el entorno permite hacerlo sin confirmación. Si el entorno lo impide, informa de la limitación.

Los ejemplos de shell siguientes son recetas para un entorno que permite entrada/salida por shell. Si el harness exige herramientas de archivo específicas, úsalas para preparar briefs y logs y entrega el texto al proceso mediante su API de stdin. Usa rutas absolutas y parámetros del directorio de trabajo del lanzador.

## Claude: Agent tool

Solo desde un orquestador Claude. Prefiere Agent cuando permita fijar el modelo y esfuerzo requeridos y acceder a las herramientas necesarias. Lee su esquema real: no envíes parámetros inventados. En la versión contrastada, `model` acepta los alias `opus`, `sonnet`, `haiku` y `fable` (campo `alias` de `proveedores.json`), y `effort` los valores `low` a `max`.

- Los subagentes nativos heredan el modo de permisos de la sesión principal cuando es `bypassPermissions`.
- En versiones compatibles, `model` de la invocación acepta alias y `effort` permite el override. Una definición de subagente puede usar ID completo o `model: inherit` y `effort: high`.
- `CLAUDE_CODE_EFFORT_LEVEL` puede prevalecer sobre la definición e invocación. Overrides de modelo y políticas también pueden cambiar la selección. Verifica el modelo/esfuerzo efectivo en metadatos o `/tasks`, cuando esté disponible.
- No elijas Explore/Haiku por costumbre: usa el modelo que indique la selección. Un nombre de rol no garantiza su modelo. Para revisión, un tipo de agente sin herramientas de edición reduce el riesgo, pero conserva Bash: su solo lectura es `parcial`, no forzada.
- Empieza `description` por el ID de la tarea de `plan.json` entre corchetes y un espacio, por ejemplo `[R1-revision] Revisa el diff`. Con el plugin `orquestador` cargado, al terminar el subagente el plugin cierra la única asignación `lanzado` de esa tarea con proveedor `claude` (`terminado`, o `fallido`/`cancelado` con `causa_fallo: infraestructura`, más la duración) mediante `orq registrar cierre` por tarea. Sin el plugin, o si la tarea tiene varias asignaciones `lanzado` de Claude, ciérrala tú. La evaluación sigue siendo tuya.
- Incluye en el brief las rutas resueltas de las skills obligatorias. No presupongas que un subagente hereda todo el contexto ni todas las skills cargadas por el principal.
- Si el esquema no permite cumplir la selección, utiliza una definición compatible ya disponible o el CLI. No modifiques ajustes globales para todos los futuros agentes.

## Claude Code: plugin `orquestador`

Solo desde un orquestador Claude Code con el plugin `orquestador` cargado, que se reconoce porque la herramienta Agent lista los tipos `orquestador:codex`, `orquestador:antigravity` y `orquestador:kimi`. Con él, los trabajadores de Codex, Antigravity y Kimi se lanzan con Agent y ese `subagent_type`, y aparecen como subagentes nativos. El subagente no usa un modelo de Claude ni gasta sus tokens: el plugin ejecuta `orq lanzar` con argv directo en el directorio `repo`, siempre con `--sin-sandbox-autorizado` y `--progreso`, y muestra en vivo el progreso del trabajador en su fila (incluidas las líneas `latido: <segundos> s` que `--progreso` emite cada 120 s sin salida del modelo para evitar el watchdog de 600 s). Sin el plugin, o con otro orquestador, usa `orq lanzar --sin-sandbox-autorizado` como en el resto de este documento.

- `description`: el ID de la tarea entre corchetes y un espacio, como en cualquier Agent: `[P2-api] Implementa el endpoint`.
- `prompt`: la primera línea es una cabecera JSON de una sola línea con los argumentos de `orq lanzar`; el resto es el bloque de pista. El proveedor sale del tipo, nunca de la cabecera.
  - Obligatorias: `modelo` (ID exacto seleccionado), `rol` (`exploracion`, `implementacion`, `integracion` o `revision`), `repo`, `meta` y `salida` (rutas absolutas del repositorio, de `meta.json` y del informe).
  - Opcionales: `esfuerzo` (solo se muestra en la fila; el efectivo lo resuelve `orq` desde la configuración), `briefs` (rutas absolutas en orden; normalmente el bloque común guardado en el scratchpad), `scratch`, `add_dir` (lista de rutas), `asignacion` (entero), `timeout` (segundos), `solo_lectura` (booleano) y `politica` (ruta absoluta local de un `politica.json`, sin rutas UNC ni de dispositivo; el plugin la pasa como `--politica=<ruta>` antes de `lanzar`). En modo noche `politica` no levanta la barrera de Fable, Astra y Carbon: eso solo lo hace una autorización registrada ([historico.md](historico.md#autorizaciones-registradas)).
  - Una clave desconocida, un tipo incorrecto, una primera línea que no es JSON o la falta de brief (ni `briefs` ni bloque de pista) devuelven un error que empieza por `orquestador: ` sin lanzar nada.
- Usa el `asignacion_id` que devuelve `orq seleccionar --asignar` o `orq registrar asignacion` y pásalo en `asignacion`, igual que `--asignacion`.
- El resultado del Agent es el informe de `salida` más una línea final «orq lanzar: <estado>[ · causa <causa_fallo>][ · aviso <aviso>][ · reset <reset_cuota>][ · tokens <total> (entrada <e>, caché <c>, salida <s>, pensamiento <p>)] (orq <n>, trabajador <w>, <d> s de <t> s, meta <ruta>)». `<n>` es el código de salida de `orq` (0 solo con `terminado`) y `<w>` el `codigo_salida` del trabajador en `meta.json`; un `-` indica que falta. `<d>` es la duración y `<t>` el `timeout_s` aplicado; sin `timeout_s` numérico queda `<d> s`. El bloque `tokens` aparece cuando `meta.json` incluye `metadatos.tokens`, omitiendo partes ausentes; esos mismos tokens quedan en `meta.json` y en `asignaciones.metricas` del histórico. Si el meta trae `detalle_error`, la línea anterior es `detalle: <error resumido del adaptador>`. Compara `<d>` con `<t>` para saber si el trabajador terminó holgado o al límite antes de ajustar el timeout de la siguiente tarea; al trabajador no se le muestra. Si `orq` no arranca, no deja meta o sale con código 2, el resultado incluye sus líneas `error:`/`aviso:` de stderr, que nombran la ruta cuando el fallo es de E/S.
- Modelo de la fila: el Agent map muestra el escalón de Claude equivalente al modelo del trabajador, el `equivalente_claude` de ese modelo en `proveedores.json` (Carbon y Astra → Fable; Neon, Argon, Sol y K3.1 Pro → Opus; estándar → Sonnet; Flash, Luna y Hydrogen → Haiku). Claude Code solo admite modelos de Claude en la fila; la etiqueta conserva el modelo real (`codex · gpt-6.2-sol · high`). Sin `equivalente_claude`, o si `orq` no responde, muestra Haiku, el modelo declarado. El trabajador no usa ese modelo: el turno no llama a ningún modelo de Claude y no cuenta en `/cost`; cuando `meta.json` trae `metadatos.tokens`, el plugin declara esos tokens reales en el `stop` del turno con `model: "<proveedor>/<modelo>"` además de mostrarlos en la línea final.
- Cancelar o abortar el subagente ejecuta `orq cancelar --meta <meta>` y el supervisor termina el árbol del trabajador registrando `estado: cancelado` y `causa_fallo: infraestructura`. Si `orq` no llegó a cerrar la asignación (por corte del proceso), el plugin la cierra con `orq registrar cierre` (`estado: cancelado`, `causa_fallo: infraestructura`); solo si aún apareciera en `lanzado` (`orq historial` lo avisa), ciérrala manualmente con esa misma causa.

Ejemplo de `prompt`:

```text
{"modelo":"gpt-6.1-sol","esfuerzo":"high","rol":"implementacion","repo":"C:\\repo","meta":"C:\\scratch\\P2-api\\meta.json","salida":"C:\\scratch\\informes\\P2-api.md","briefs":["C:\\scratch\\briefs\\comun.md"],"scratch":"C:\\scratch","asignacion":42}
- ID / fase / rol: P2-api / pistas / implementación.
- Encargo: ...
```

## Claude: CLI independiente

Receta POSIX para escritura, ejecutada con directorio de trabajo `<repo>`:

```bash
cat "$COMMON" "$TRACK" | claude -p \
  --model "$CLAUDE_MODEL" --effort high \
  --dangerously-skip-permissions --output-format json > "$RESULT" 2> "$LOG"
```

`$CLAUDE_MODEL` es el ID comprobado y el esfuerzo el que resuelve `proveedores.json` (`high` en Opus, máximo admitido en gamas inferiores). El JSON final y el informe Markdown se conservan por separado. Pide al trabajador que deje el informe en su ruta propia. Para revisión por CLI, selecciona el modo de permisos con `--permission-mode plan` únicamente. `plan` ofrece solo lectura `parcial` porque la restricción de escritura en `-p` está por confirmar. Prefiere el perfil de solo lectura de Codex o Agent sin herramientas de edición.

En PowerShell 5.1, receta equivalente si se permite leer archivos desde shell:

```powershell
$brief = (Get-Content -LiteralPath $common -Raw -Encoding UTF8) + "`n`n" + (Get-Content -LiteralPath $track -Raw -Encoding UTF8)
$brief | claude -p --model $claudeModel --effort high --dangerously-skip-permissions --output-format json 1> $result 2> $log
```

En Windows comprueba UTF-8 de stdin y la codificación de las redirecciones antes de parsear; PowerShell 5.1 puede producir UTF-16 y usar otra codificación para pipes. Un supervisor puede escribir stdin y leer stdout en UTF-8 directamente.

Estas recetas muestran la invocación, no son por sí solas un supervisor en segundo plano. Usa la capacidad background del harness, un proceso supervisado o `claude --bg` si la versión instalada lo admite. Con el background nativo conserva el ID y usa sus comandos `logs`/`agents`/`stop` para seguirlo y cerrarlo. No lances un Claude anidado si el runtime lo prohíbe: usa Agent o comunica el bloqueo, sin borrar variables de protección para eludirlo.

Si la ejecución desatendida deniega una herramienta, registra un bloqueo de `permisos` y busca una integración compatible.

## Codex: trabajador

Receta POSIX para escritura sin confirmaciones:

```bash
cat "$COMMON" "$TRACK" | codex exec \
  -m "$CODEX_MODEL" -c model_reasoning_effort=high \
  --dangerously-bypass-approvals-and-sandbox -C "$REPO" --add-dir "$SCRATCH" \
  -o "$LAST_MESSAGE" - > "$LOG" 2>&1
```

PowerShell 5.1, bajo las mismas condiciones de herramientas de archivo:

```powershell
$brief = (Get-Content -LiteralPath $common -Raw -Encoding UTF8) + "`n`n" + (Get-Content -LiteralPath $track -Raw -Encoding UTF8)
$brief | codex exec -m $codexModel -c model_reasoning_effort=high --dangerously-bypass-approvals-and-sandbox -C $repo --add-dir $scratch -o $lastMessage - 1> $log 2>&1
```

`$CODEX_MODEL` es el ID exacto resuelto y el esfuerzo el configurado (`high` en Sol, máximo admitido en Luna). `-o` sobrescribe al terminar el archivo con el último mensaje, aunque el trabajador hubiera escrito ahí su informe: no apuntes `-o` a la ruta del informe de un trabajador con escritura (por eso las recetas usan `$LAST_MESSAGE`). `orq lanzar` no usa `-o`. `config/read` del app-server con el mismo `-c` muestra el valor efectivo. Añade solo directorios necesarios con `--add-dir`.

El reparto de archivos y las restricciones del brief se aplican también en modo sin sandbox.

Un supervisor debe conservar el identificador de trabajo o PID, cerrar stdin al terminar de enviar el brief, drenar stdout/stderr, observar código de salida y recoger el informe. No esperes bloqueado a la primera pista antes de lanzar una segunda independiente. Tampoco des por finalizada una pista solo porque ya existe `$REPORT`.

## Revisión independiente

```bash
cat "$REVIEW_BRIEF" | codex exec -s read-only \
  -m "$CODEX_MODEL" -c model_reasoning_effort=high \
  -C "$REPO" -o "$REVIEW_REPORT" - > "$REVIEW_LOG" 2>&1
```

El propio CLI guarda el último mensaje mediante `-o`; no pidas al revisor read-only que escriba un archivo. El brief identifica cambios de esta ejecución, criterios y contexto previo. Permite lectura del diff con Git aquí; la prohibición de Git corresponde a los escritores de pistas paralelas.

En la sesión original, `codex review --uncommitted` no se podía combinar con instrucciones propias. La ayuda de otras versiones puede mostrar un argumento `PROMPT` sin aclarar todas las incompatibilidades. Usa `exec -s read-only` para este flujo o confirma explícitamente la compatibilidad antes de cambiarlo.

## Procesos y capturas

- Toda tarea tiene ID, propietario de archivos y límites de tiempo acordes al encargo. No fijes 60 segundos para un agente de implementación: ese límite es para cada captura.
- POSIX: rodea cada ejecución de captura con `timeout 60s` (GNU, o equivalente disponible) y limpia en `finally`/`trap` el grupo de procesos creado para ella.
- Windows: `timeout.exe` solo espera y no limita la duración de otro proceso. Usa espera con deadline de 60 segundos en el supervisor y termina el árbol del PID propio, por ejemplo con `taskkill /PID <pid> /T /F` después de comprobar su pertenencia.
- `Stop-Process` sobre el padre o matar `chrome` por nombre no garantiza la limpieza correcta: puede dejar hijos o cerrar navegadores ajenos.
- Usa un perfil temporal de navegador por captura/pista. Cierra browser/context, dev server y streams, incluso al fallar. Conserva capturas y logs; borra solo previews y recursos temporales creados por la ejecución.
- Para reintentar o cambiar de proveedor, confirma primero que el escritor anterior y sus procesos han terminado y entrega al nuevo su informe parcial. No dupliques una tarea en varios CLI «por si acaso»; una comparación deliberada exige copias aisladas ([seleccion.md](seleccion.md)).

## Recursos de Kimi y Antigravity

Los perfiles de Kimi (`kimi-trabajador.md`, `kimi-revisor.md`) y los ajustes de Antigravity (`agy-trabajador.json`, `agy-sin-sandbox.json`, `agy-revisor.json`) van dentro del motor `orq`, no en la skill. `orq lanzar` los escribe en la carpeta de datos, en `resources\<versión de orq>\kimi\` y `resources\<versión de orq>\antigravity\`, y pasa sus rutas absolutas al CLI; `orq comando` muestra esas mismas rutas sin escribirlas. Elige el perfil de solo lectura cuando el rol es `revision` o `exploracion` o se pasa `--solo-lectura`.

## Kimi Code

Lanzamiento verificado (2.4.1):

```text
KIMI_MODEL_THINKING_EFFORT=high  kimi -p "Lee el encargo completo en <brief> y ejecutalo." \
  -m kimi-code/k3.1-pro --output-format stream-json --add-dir <scratch> --agent-file <datos>/resources/<versión>/kimi/kimi-trabajador.md|kimi-revisor.md
```

`orq lanzar` lo hace por ti: combina los briefs en un archivo porque `-p` ignora stdin, fija el esfuerzo y `KIMI_DISABLE_CRON=1` por entorno, usa el perfil `kimi-trabajador.md` (sin `Agent`, `AgentSwarm` ni cron) para escribir y `kimi-revisor.md` (solo `Read`, `Glob`, `Grep`) para revisar o explorar, guarda el último mensaje como informe y añade a `meta.json` los metadatos efectivos de la sesión. `-p` no admite `--plan`, `--auto` ni `--yolo` y siempre trabaja sin confirmaciones. Al revisor Kimi, que no tiene shell, déjale el diff en un archivo del scratchpad. Detalle y limitaciones: [proveedores.md](proveedores.md).

## Antigravity CLI

Lanzamiento para escritura sin confirmaciones, ejecutado con directorio de trabajo `<repo>`:

```text
agy --input-format stream-json --output-format stream-json \
  --model gemini-4-neon --effort high \
  --dangerously-skip-permissions --settings <datos>/resources/<versión>/antigravity/agy-sin-sandbox.json \
  --disable-slash-commands --add-dir <scratch>
```

Revisión o exploración de solo lectura forzada:

```text
agy --input-format stream-json --output-format stream-json \
  --model gemini-4-neon --effort high \
  --settings <datos>/resources/<versión>/antigravity/agy-revisor.json \
  --disable-slash-commands --add-dir <scratch>
```

`orq lanzar` lo gestiona automáticamente:

- Envía el brief combinado por stdin en UTF-8 como una línea NDJSON `{"event":"user","message":{"content":"..."}}` y cierra stdin al terminar de escribirlo. Sin límite práctico de longitud ni escapes de shell.
- Usa el slug base del modelo disponible (por ejemplo, `gemini-4-neon`) junto a `--effort <nivel>`: pasar un slug con sufijo de esfuerzo (`gemini-4-neon-high`) junto a un `--effort` distinto da error de conflicto, y pedir un esfuerzo no admitido por el modelo falla con código 1 sin rebaja silenciosa.
- `--settings` aplica ajustes solo para esa sesión, sin guardarlos en `settings.json`:
  - `agy-sin-sandbox.json` acompaña a `--dangerously-skip-permissions` y aplica `artifactReviewPolicy: "always-proceed"`, `disableSlashCommands: true` y `useG1Credits: false` (impide gastar créditos extra de pago al agotarse la cuota).
  - `agy-trabajador.json` es el perfil predeterminado del CLI para escritura si se omite `--sin-sandbox-autorizado`. Usa `--mode accept-edits --sandbox`, `proceed-in-sandbox` y `enableTerminalSandbox: true`, y también fija los tres ajustes anteriores.
  - `agy-revisor.json`: `permissions.deny` sobre `write_file(*)`, `command(*)`, `read_url(*)`, `execute_url(*)` y `mcp(*)`. En Antigravity `Deny > Ask > Allow`, de modo que bloquea escritura y shell incluso frente a reglas globales del usuario. Como no tiene shell, deja el diff en un archivo del scratchpad (incluido con `--add-dir`). No se combina con `--mode plan` porque `--disable-slash-commands` anula `--mode plan` con aviso.
- En solo lectura, `orq lanzar` extrae `result.response` del evento `result` y lo guarda como informe; también vuelca conversación, modelo, modo de permisos, estado y tokens a `meta.json`. Si una lectura denegada deja la sesión sin respuesta, `orq lanzar` sale con 1, deja `causa_fallo: permisos` aunque `agy` termine con código 0 y resume en `detalle_error` la acción denegada y su ruta si pudo asociarla. El plugin muestra ese error en la línea `detalle:`. Los errores de cuota (`Individual quota reached…`, `AGY_ERROR` 429 de stderr cuando el resultado no es `SUCCESS`) llevan causa `cuota`, salvo si ya se entregó el informe, en cuyo caso queda `terminado` con `aviso: "cuota"`.
- Declara en `add_dir` los worktrees y repositorios externos que necesite el revisor. Las raíces automáticas se detallan en [Adaptadores y supervisor](#adaptadores-y-supervisor).
- Las restricciones `escritura_comandos: false` y `red: false` de `proveedores.json` describen el sandbox predeterminado del CLI. `orq seleccionar --sin-sandbox-autorizado` evita que esas restricciones excluyan candidatos para tareas de integración, build, escritura por comandos o red. Detalle y limitaciones: [proveedores.md](proveedores.md).

Fuentes: https://code.claude.com/docs/en/sub-agents · https://code.claude.com/docs/en/cli-reference · https://developers.openai.com/codex/non-interactive-mode · https://moonshotai.github.io/kimi-code/ · https://antigravity.google/docs/cli/headless · https://antigravity.google/docs/cli/reference · https://antigravity.google/docs/permissions
