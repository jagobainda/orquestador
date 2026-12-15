# Proveedores, modelos y presupuestos

`proveedores.json` es la fuente declarativa. Valida siempre con `orq validar`: los errores indican la ruta exacta (`proveedores[codex].modelos[gpt-6-luna].esfuerzo: ...`). Las claves desconocidas se rechazan para detectar erratas; las notas libres empiezan por `_`. No guardes credenciales: cada CLI usa su propia autenticación.

## Carpeta de datos y primera instalación

`proveedores.json`, `politica.json` e `historico.sqlite3` existen en una sola copia, en la carpeta de datos de Orquestador Desktop (`%LOCALAPPDATA%\OrquestadorDesktop` en Windows, o `ORQ_DATA_DIR`), compartida por cualquier orquestador. Edítalos ahí; la skill no tiene copia propia. `--config`, `--politica` y `--db` solo sustituyen un archivo para un comando concreto.

Si `orq` responde que no hay configuración, la carpeta de datos está vacía. Con confirmación del usuario hay dos caminos:

- Importar los datos de la versión anterior de la skill:

  ```
  orq migrar --desde <carpeta de la skill anterior> [--historico <archivo>] [--sobrescribir]
  ```

  Copia `proveedores.json` y `politica.json` de `--desde` y el histórico real (`--historico`, si no `ORQUESTADOR_HISTORICO`, si no `%LOCALAPPDATA%\orquestador\historico.sqlite3`), aplica las migraciones de esquema y no modifica el origen. Devuelve `{ok, cambiado, avisos}`. Es idempotente: con datos lógicamente iguales no cambia nada. Se detiene con código 1 si las dos copias instaladas de la skill (`~/.claude/skills/orquestador` y `~/.agents/skills/orquestador`) difieren en su configuración, si el histórico de origen está en uso o si la carpeta de datos ya tiene datos distintos; en ese último caso, `--sobrescribir` los reemplaza tras guardar una copia en `backups\` de la carpeta de datos. Las copias de `historico.sqlite3` dentro de la skill se ignoran y se informan en `avisos`.
- Abrir la aplicación, que instala una configuración inicial cuando la carpeta de datos no tiene ninguna.

Para llevar la configuración y el histórico a otro equipo, copia `proveedores.json`, `politica.json` e `historico.sqlite3` de la carpeta de datos cuando no haya ninguna ejecución de `orq` en curso.

## Activar y desactivar proveedores

Cuando el usuario quiera apagar o encender un proveedor:

```
orq proveedor desactivar <id>
orq proveedor activar <id>
```

Devuelven `{proveedor, habilitado, estado_verificacion}`. Solo cambian `habilitado` del proveedor (los modelos no se tocan) con la misma validación que `orq validar`: no se puede activar un proveedor cuyo `estado_verificacion` no sea `verificado`. El interruptor del panel de proveedores de la aplicación hace lo mismo. El cambio afecta a las selecciones y lanzamientos posteriores, no a los trabajadores ya lanzados; desactivar el proveedor del propio orquestador solo afecta a sus trabajadores, no a la sesión principal. Vuelve a ejecutar `orq comprobar` y `orq cuota` si activas uno durante una ejecución.

## Conceptos

- **Proveedor**: entorno de ejecución con su autenticación (Claude Code, Codex CLI, Kimi Code, Antigravity CLI).
- **Integración**: cómo se lanza un trabajador de ese proveedor: `nativo` (herramienta de la sesión, por ejemplo Agent en Claude, solo usable si el orquestador es de ese proveedor: `solo_desde`), `cli` (adaptador con ejecutable fijo) o `simulado` (pruebas).
- **Modelo**: ID exacto aceptado por la integración, con `alias` opcional para la herramienta nativa.
- **Versión** y **familia**: las estadísticas se separan por versión; la familia enlaza versiones para la referencia provisional.
- **Presupuesto**: cuota de suscripción con sus medidores. Varios modelos pueden consumir el mismo; un modelo puede consumir varios (global y específico). Nunca se suman entre proveedores.

## Campos

Proveedor: `id`, `nombre`, `habilitado`, `estado_verificacion` (`verificado` | `parcial` | `pendiente`; solo `verificado` puede habilitarse), `verificacion` (fecha, versión del CLI, qué se comprobó), `integraciones`, `orden_esfuerzos` (ascendente, propio del proveedor), `concurrencia_max`, `timeouts_s` por rol, `modelo_predeterminado`, `modelos`.

Integración: `adaptador` (registrado en el motor `orq`), `tipo`, `ejecutable` (solo los permitidos para ese adaptador), `solo_desde`, `escritura`, `solo_lectura` (`forzada` por sandbox, `parcial` por modo de permisos o tipo de agente, `no_verificada`, `no`), `esfuerzo_por_invocacion` (false si el CLI no permite fijarlo en cada lanzamiento), `escritura_comandos` (opcional, por defecto `true`; `false` si el sandbox de terminal impide a los comandos escribir en repo/scratch) y `red` (opcional, por defecto `true`; `false` si el sandbox bloquea red).

Modelo: `id`, `alias`, `familia`, `version`, `gama` (`premium` | `estandar` | `ligero`; hipótesis de configuración para el arranque sin histórico, null obliga a deshabilitar), `habilitado`, `esfuerzos` (valores verificados), `esfuerzo` (valor explícito o `maximo`), `esfuerzo_predeterminado`, `presupuestos`, `roles` opcional, `hipotesis` opcional (`categoria → favorable|desfavorable`, solo desempata).

Presupuesto: `proveedor`, `nombre`, `fuente_cuota` (`claude-usage` | `codex-app-server` | `kimi-usages` | `antigravity-usage` | `manual`), `medidor` (`{"scope": null}` para medidores Claude sin scope, `{"scope": "<valor>"}` para uno específico, `{"limit_id": "<id>"}` para Codex, `"kimi"` para Kimi o el slug de grupo en Antigravity como `"gemini-models"`, `"gemini-4-argon"`, `"claude-and-gpt-models"`, `{}` en manual), `reserva_cierre_pct`, `umbral_presion_pct`, y opcionalmente `perfil` (`normal` | `breve`; con `breve`, máximo 1 en vuelo y solo tareas breves/revisión/exploración/complejidad baja, nunca pistas largas de implementación) y `max_en_vuelo` (1-8, límite de concurrencia por presupuesto). Los medidores leídos que no casan con ningún presupuesto aparecen como aviso: decide si añadir un presupuesto específico.

## Añadir un modelo

0. Respeta `modelos_prohibidos` de `politica.json` (nunca variantes highspeed ni versiones antiguas): añade solo la versión vigente. `orq comprobar --catalogo` avisa automáticamente si el catálogo de un proveedor ofrece una versión más nueva que la habilitada en una familia configurada y sugiere el alta y el `modelo banear` de la anterior (no la modifica sola).
1. Comprueba el ID y los esfuerzos admitidos con el catálogo (`orq modelos --proveedor codex`) o los metadatos de una sesión real.
2. Añade la entrada en `proveedores.json` de la carpeta de datos con su `familia`, `version`, `gama` y presupuestos. Si sustituye a una versión anterior, conserva la anterior deshabilitada o retírala: el histórico de la versión antigua solo servirá como referencia provisional.
3. `orq validar`.

## Añadir un proveedor

1. Verifica la interfaz real del CLI con `--help`, `--version` y documentación oficial: modo no interactivo, entrada del brief (stdin o archivo), selección de modelo, esfuerzo por invocación, modo de solo lectura forzado, salida final, códigos de salida y consulta de cuota sin generar turnos. No inventes flags, modelos ni endpoints.
2. Si su CLI necesita argv propios, hace falta un adaptador nuevo en el motor `orq` (código de Orquestador Desktop, con sus pruebas de argv) y una versión instalada que lo incluya; la skill no puede añadirlo. La lógica de selección no cambia.
3. Declara proveedor, presupuesto y modelos con `habilitado: false` y `estado_verificacion: parcial` mientras falte algo.
4. Con autorización del usuario, haz una prueba mínima real (encargo de solo lectura trivial) y otra de escritura en un directorio temporal; anota en `verificacion` qué se comprobó. Solo entonces marca `verificado` y actívalo con `orq proveedor activar <id>`.

## Kimi Code (2.4.1, verificado el 2026-11-05)

Habilitado con `kimi-code/k3.1-pro`. Su gama `premium` es una hipótesis de configuración para el arranque sin histórico, no un rendimiento demostrado; cámbiala a `estandar` si prefieres que gane evidencia primero en tareas de bajo riesgo. **Por decisión del usuario solo se usa `kimi-code/k3.1-pro`**: las variantes `highspeed`, K3, K3-256k y `kimi-for-coding` (K2.x) están en `modelos_prohibidos` de `politica.json` y no pueden habilitarse ni seleccionarse. `orq modelos --proveedor kimi` lista el catálogo con sus esfuerzos.

Comprobado con peticiones mínimas reales:

- `kimi -p <prompt> -m <alias> --output-format stream-json` termina con código 0. En stdout salen eventos JSONL `system.version`, `assistant`/`tool` y `session.resume_hint`; pensamiento y avisos van a stderr.
- `-p` **ignora stdin**: `orq lanzar` escribe el brief combinado junto a `meta.json` y le pasa su ruta en el prompt.
- `-p` rechaza `--plan`, `--auto` y `--yolo` y trabaja siempre en modo `auto`, sin confirmaciones.
- Esfuerzo por invocación con `KIMI_MODEL_THINKING_EFFORT`, comprobado en el registro de sesión. Un valor no admitido devuelve 400 y código de salida 1, sin rebaja.
- Perfiles `--agent-file` cuyo cuerpo incluye `${base_prompt}`, de modo que conservan el prompt por defecto y cargan `AGENTS.md`, skills y plugins. Van dentro de `orq`, que los escribe en la carpeta de datos al lanzar ([cli.md](cli.md#recursos-de-kimi-y-antigravity)):
  - `kimi-trabajador.md` (escritores): `disallowedTools: [Agent, AgentSwarm, CronCreate, CronList, CronDelete]`. Impide orquestación recursiva y tareas programadas.
  - `kimi-revisor.md` (revisión y exploración): `tools: [Read, Glob, Grep]`. Solo lectura forzada por lista de herramientas.
- `KIMI_DISABLE_CRON=1` en el entorno del trabajador, para que una tarea programada no mantenga vivo el proceso.
- No hay equivalente a `codex -o`: en solo lectura, `orq lanzar` guarda como informe el último mensaje.
- Metadatos efectivos (modelo, esfuerzo, perfil, herramientas activas o denegadas, `AGENTS.md`, modo de permisos y tokens) en `~/.kimi-code/sessions/*/<sesión>/agents/main/wire.jsonl`. `orq lanzar` los extrae a `meta.json` sin leer mensajes; esos archivos pueden contener prompts y salidas: no los publiques.
- Cuota y catálogo por la API local de `kimi web`, sin turnos ni credenciales ([cuotas.md](cuotas.md)).

Diferencias con Codex que siguen vigentes:

- **Sin sandbox de escritura.** Las reglas `[[permission.rules]]` de `config.toml` pueden limitar `Write`/`Edit` por rutas, pero son configuración global del usuario y `Bash` las elude. La propiedad de archivos de un escritor Kimi depende del brief y del validador de plan.
- **El revisor no tiene shell.** No hay `Bash` de solo lectura: el orquestador debe dejar el diff y las salidas relevantes en archivos del scratchpad (incluido con `--add-dir`). Los patrones `Bash(git diff*)` son un glob textual, no una frontera segura.
- Códigos de salida observados en el bundle (no documentados como API estable): 0 normal, 1 error de arranque o turno, 4 sesión ocupada (trátalo como `infraestructura`).
- Reintentos: hasta 10 por paso en errores transitorios; un 429 por cuota no se reintenta. No actives `KIMI_CODE_INFINITE_RETRY`. En `-p` no hay límite de pasos por turno: el deadline del supervisor es el límite real.
- Una consulta abierta de investigación consumió unos 2,3 M tokens de entrada y ~17 puntos de la ventana de 5 h: acota los encargos de exploración.

## Antigravity CLI (1.5.14, verificado el 2026-11-21)

Habilitado con modelos vigentes comprobados en `agy models` (`orq modelos --proveedor antigravity` agrupa los slugs `<base>-<esfuerzo>` en sus modelos base y esfuerzos admitidos):

- `gemini-4-neon` (`premium`, esfuerzos `low`/`medium`/`high`/`xhigh`, política `high`, presupuesto `antigravity-gemini`).
- `gemini-4-argon` (`premium`, esfuerzos `low`/`medium`/`high`, política `high`, presupuesto `antigravity-argon` en Pro; en Ultra comparte `antigravity-gemini`).
- `gemini-4-hydrogen` (`estandar`, esfuerzos `low`/`medium`/`high`/`xhigh`, política `maximo` → `xhigh`, presupuesto `antigravity-gemini`).
- `gemini-3.8-flash` (`ligero`, esfuerzos `low`/`medium`/`high`, política `maximo` → `high`, presupuesto `antigravity-gemini`).
- `claude-opus-5-5` (`premium`, `low`/`medium`/`high`, política `high`) y `claude-sonnet-5-5` (`estandar`, `low`/`medium`/`high`, política `maximo` → `high`) bajo la cuota 3P de Antigravity (`antigravity-3p`, configurado con `perfil: "breve"` y `max_en_vuelo: 1`: cuota muy pequeña, reservar para tareas cortas y difíciles como revisiones puntuales o diagnósticos, nunca pistas largas de implementación).
- Declarados deshabilitados: `gemini-pro-orchestrator-neon` y `gemini-pro-orchestrator-g1-pro` (modos compuestos planificador+ejecutor con esfuerzo no ajustable, útiles para identificar la sesión orquestadora en `capacidad.json` pero no como trabajadores) y `gpt-oss-120b` (gama sin clasificar, retirada prevista el 2026-11-30). Versiones antiguas (`gemini-3.7-flash*`, `gemini-3.6-flash*`, `gemini-3.1-pro*`, `claude-*-4-6*`) bloqueadas en `modelos_prohibidos` de `politica.json`.

Comprobado con peticiones mínimas reales:

- `agy --version` devuelve `1.5.14` (rc 0). `agy models` lista los slugs disponibles de la cuenta.
- `agy -p "/model" --model <base> --effort <nivel> --output-format json` resuelve el modelo base y el esfuerzo sin generar turnos (`num_turns: 0`); un esfuerzo no admitido por el modelo (p. ej. `gemini-4-argon --effort xhigh`) o un conflicto entre sufijo y `--effort` fallan con rc 1 y `status: "ERROR"`, sin rebaja silenciosa.
- `--input-format stream-json --output-format stream-json` recibe el brief UTF-8 por stdin como evento NDJSON `{"event":"user","message":{"content":"..."}}` y emite `init`, `step_update` y `result` (con `conversation_id`, `status`, `response`, `duration_seconds` y `usage`). Al cerrar stdin tras completar el turno sale con rc 0.
- Escritura (`--mode accept-edits --sandbox --settings <ruta de agy-trabajador.json> --disable-slash-commands --add-dir <scratch>`): crea/edita archivos UTF-8 en repo y scratchpad sin confirmaciones interactivas, ejecuta comandos dentro del sandbox del SO (`proceed-in-sandbox`), desactiva la expansión de slash commands en prompts y fija `useG1Credits: false` para no consumir créditos extra de pago.
- Solo lectura forzada (`--settings <ruta de agy-revisor.json> --disable-slash-commands --add-dir <scratch>`): `permissions.deny` sobre `write_file(*)`, `command(*)`, `read_url(*)`, `execute_url(*)` y `mcp(*)` deniega las escrituras en el motor de permisos (`Deny > Ask > Allow`, verificado con intento de `write_file` rechazado) mientras permite `read_file` en repo y scratchpad; `orq lanzar` guarda `result.response` como informe final.
- Cuota sin turnos con `agy -p "/usage" --output-format json` (`num_turns: 0`, `command.data.groups[]`; [cuotas.md](cuotas.md)).

La skill usa `orq lanzar --sin-sandbox-autorizado` para escribir con `--dangerously-skip-permissions --settings <ruta de agy-sin-sandbox.json>`. Ese perfil mantiene `artifactReviewPolicy: "always-proceed"`, `disableSlashCommands: true` y `useG1Credits: false`. Para revisión y exploración, `orq` da prioridad a `agy-revisor.json`. `orq lanzar` resuelve las rutas de los tres perfiles ([cli.md](cli.md#recursos-de-kimi-y-antigravity)).

Diferencias y limitaciones relevantes:

- **Lectura fuera del workspace (`read_file` denegado).** En headless, `agy` aborta la sesión al primer `read_file` fuera del repo y los `--add-dir` (con `response` vacío y `denied_actions` no vacío, clasificado como `fallido`/`permisos`). El adaptador añade `~/.claude/skills` y `~/.agents/skills` (cuando existen) con `--add-dir`; pasa con `--add-dir` cualquier otro directorio de consulta necesario (p. ej. `~/.cargo/registry/src` u otros registros de dependencias).
- **Sandbox predeterminado del CLI (`escritura_comandos: false`, `red: false`).** Al ejecutar `orq lanzar` sin la bandera, las herramientas de archivo escriben en repo/scratch, pero los comandos del terminal sandbox no pueden escribir en repo ni en `--add-dir` ni salir a red. Estas restricciones afectan a builds locales (`CARGO_TARGET_DIR` en repo), scripts que escriban evidencias e integración.
- **El revisor no tiene shell.** Al denegar `command(*)`, el orquestador debe dejar el diff y salidas relevantes en archivos dentro del scratchpad (`--add-dir`), igual que en Kimi.
- **Modo `auto` dependiente de la cuenta.** En cuentas donde `auto` no está disponible, `agy` emite aviso y degrada a `default` (que soft-deniega escrituras en headless). Por eso el modo con sandbox de `orq` usa `--mode accept-edits`.
- **Sin perfil de herramientas para deshabilitar `invoke_subagent` por flag.** Las herramientas de subagentes siguen expuestas en el esquema de `agy` headless; la prohibición de orquestación recursiva recae en el brief (y en `permissions.deny` en solo lectura).
- **Directorio de artefactos de Antigravity.** Si `cwd` apunta dentro de `~/.gemini/antigravity-cli/brain/<otra-sesion>`, `write_file` rechaza escribir en un directorio de artefactos ajeno; usa siempre un repositorio o directorio temporal normal como `--repo` y `--scratch`.
- **Orquestación desde Antigravity.** Los subagentes nativos (`invoke_subagent`) solo admiten gamas (`inherit`, `flash_lite`, `flash`, `pro`) sin slug ni `--effort`, por lo que `antigravity-cli` es el adaptador registrado también cuando Antigravity orquesta. Consulta la [receta de ejecución](cli.md#orquestador-distinto-de-claude) si la sesión tiene activo el sandbox de terminal.
