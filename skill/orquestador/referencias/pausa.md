# Pausa y reanudación

## Disparadores

- **Pausa:** «pausa», «para un momento», «voy a apagar el equipo» o equivalente referido a esta sesión de orquestación.
- **Reanudación:** «reanuda», «sigue», «continúa» tras una pausa.
- Ignora mensajes que hablen de una función de pausa del producto o de pausar otra cosa.
- La reanudación es solo desde este mismo chat.
- En modo noche también se atiende: es una orden directa del usuario, no una pregunta.

## Pausar (objetivo: 2–4 minutos)

1. Confirma en una línea. Desde ese momento no lances, selecciones, evalúes ni integres nada.
2. Anota en `estado.md` la hora y lo que está en vuelo: tarea, `asignacion_id`, proveedor/modelo, ID del agente o PID y ruta de `meta.json`.
3. A la vez:
   - A cada trabajador Claude nativo, envía `SendMessage` ordenándole parar al terminar el paso en curso, no iniciar otro comando, no revertir nada y responder con un informe que empiece por `INFORME DE PAUSA` (qué quedó hecho, qué queda a medias con archivo y línea, siguiente paso y procesos abiertos).
   - A los de Codex, Antigravity y Kimi no se les puede enviar un mensaje: dales unos 2 minutos para acabar solos. Los Claude nativos comparten ese mismo margen.
4. Al vencer el margen, corta lo que siga vivo:
   - En Claude Code, `TaskStop` sobre el subagente (nativo o `orquestador:<proveedor>`; en este último el plugin ejecuta `orq cancelar` y termina el árbol del trabajador).
   - En un `orq lanzar` directo o un `claude -p` supervisado, ejecuta `orq cancelar --meta <meta.json>`.
   - Conserva en disco lo escrito: no reviertas ni limpies.
   - Confirma que cada uno terminó antes de seguir: un Claude nativo, con su notificación de fin o de detención; uno con `orq lanzar` o del plugin, con el proceso `orq` y el PID de su `meta.json` inexistentes. Tras `TaskStop`, o si el usuario interrumpe un `orq lanzar` en primer plano, la asignación puede seguir en `lanzado` y `meta.json` en `en_curso`, porque el corte alcanza a `orq` antes de que cierre: no esperes a que cambien, lo corrige el paso 5. Si un proceso propio resiste, repite el corte sobre su árbol.
5. Histórico: cierra por ID, con `orq registrar cierre --datos <cierre.json>`, cada tarea cortada o que respondió con `INFORME DE PAUSA`. Contenido del archivo:

   ```json
   {"asignacion_id": 42, "estado": "cancelado", "causa_fallo": "infraestructura", "aviso": "pausa"}
   ```

   Hazlo siempre: con el plugin, el subagente Claude que obedeció la orden ya figura como `terminado` y este cierre lo corrige. Los campos omitidos conservan su valor; añade `duracion_s` si nadie la registró: a los Claude nativos sin el plugin y a los trabajadores cuyo `meta.json` quedó en `en_curso` (segundos desde su `inicio` hasta el corte). Sin ella, `orq progreso` no cuenta ese tiempo. Un trabajador que terminó por sí mismo dentro del margen conserva su cierre real (`terminado`, `fallido` o `timeout`), queda sin evaluar y se evalúa al reanudar. No registres evaluaciones de los cortes.
6. Detén `orq despierto` y cualquier `orq esperar` en curso (`TaskStop` sobre el comando en segundo plano), y cierra dev servers, navegadores y demás procesos propios. Nunca toques procesos ajenos.
7. Guarda el punto de reanudación en `estado.md`: por cada worktree, rama, `HEAD`, `git status --short` y `git hash-object` de cada archivo cambiado o nuevo; tareas terminadas, a medias y pendientes; IDs de agentes Claude continuables; rutas de informes y logs parciales; siguiente paso. En `plan.json`, pasa las tareas cortadas a `pendiente` y las que acabaron por sí mismas dentro del margen, a su estado real: `terminado` solo si el cierre es `terminado` y existe su entregable; si falta el entregable, `pendiente`.
8. Ejecuta `orq progreso --plan <scratch>/plan.json --ejecucion <id>` y responde con su campo `texto`, qué quedó hecho, qué se cortó, que ya se puede apagar el equipo y «escribe reanuda para seguir». Si no has podido confirmar el fin de algún proceso propio, di cuál y no digas que se puede apagar. Si aún no hay plan (pausa durante un inicio programado), responde sin progreso.

## Durante la pausa

- Anota en `estado.md` las notificaciones tardías de trabajadores que terminan y cierra su asignación si hace falta (con cierre por pausa si fue un `INFORME DE PAUSA`; si acabó por sí mismo, con su estado real, y en `plan.json` con la misma regla del entregable que en la pausa).
- Contesta preguntas del usuario sin lanzar nada.
- La ejecución sigue `en_curso` en el histórico: no ejecutes `orq registrar fin-ejecucion`.

## Reanudar

Si la pausa interrumpió un inicio programado, aún no hay plan, ejecución ni asignaciones: relanza `orq esperar` con el instante guardado, o empieza ya si ha pasado, y sigue el flujo de «Inicio programado y modo noche» de [SKILL.md](../SKILL.md#inicio-programado-y-modo-noche) sin aplicar los pasos siguientes.

1. Relee `estado.md` y `plan.json`. Compara la huella del árbol por cada worktree. Si el usuario cambió algo, tenlo en cuenta y conserva sus cambios; avisa solo si afecta a una tarea a medias o a un contrato congelado.
2. Refresca cuotas (`orq cuota --proveedor <id> --capacidad <scratch>/capacidad.json`). En modo noche, relanza `orq despierto --ejecucion <id>`. Si esperabas a un reset de cuota con `orq esperar`, relánzalo con el mismo instante; si ya pasó, sigue.
3. Evalúa primero lo que acabó por sí mismo durante la pausa; si acabó en `fallido` o `timeout`, o sin su entregable, sigue la corrección y el escalado normales.
4. Para cada tarea cortada, registra una asignación nueva con `orq registrar asignacion` **antes** de continuar o relanzar (siguiente intento, mismo modelo, sin `--fallo`, porque el corte no es un fallo ni consume `max_intentos_tarea`; [seleccion.md](seleccion.md#corrección-y-escalado)). Solo vuelve a `orq seleccionar` si el presupuesto ya no tiene margen.
5. Trabajador Claude nativo: continúa el mismo agente con `SendMessage`, que conserva su contexto tanto si respondió al informe como si se detuvo con `TaskStop` (comprobado en Claude Code). El comando que tenía a medias se perdió: pídele que relea los archivos afectados y repita ese paso, e indícale los cambios del usuario. Si el agente ya no existe (por ejemplo, se cerró la aplicación) y `SendMessage` falla, lánzalo como sesión nueva con la asignación que acabas de registrar, sin crear otra.
6. Resto de trabajadores (Codex, Antigravity, Kimi o Claude no continuable): relánzalos con un informe nuevo, un `meta.json` nuevo si usan `orq lanzar`, y un brief que parta de lo que ya hay en disco y del informe o log parcial, indicando que continúe ese trabajo sin empezar de cero ni revertirlo.
7. Duración: con el plugin, el cierre por tarea ya descarta el tiempo en pausa gracias a la asignación nueva ([historico.md](historico.md#cuándo-y-cómo-registrar)). Sin el plugin, cierra tú los Claude nativos con `duracion_s` contado desde la reanudación.
8. Actualiza `plan.json`, ejecuta `orq progreso --plan <scratch>/plan.json --ejecucion <id>`, muestra el progreso y sigue con el flujo normal.

## Casos

| Caso | Qué hacer |
| --- | --- |
| Sin trabajadores en vuelo | Salta el margen, detén `orq despierto`/`orq esperar` y procesos propios, guarda el punto de reanudación y responde con el progreso. |
| Durante la integración | Corta el integrador igual que a cualquier escritor; al reanudar continúa la misma integración y no abras pistas nuevas. |
| Durante la revisión | El corte no es una revisión válida; al reanudar, si el diff no cambió continúa el mismo revisor, y si cambió repítela sobre el diff nuevo. |
| Modo noche | Atiende la pausa (es orden del usuario), detén `orq despierto` y relánzalo al reanudar manteniendo las reglas del modo noche. |
| Durante `orq esperar` | Detén el comando (inicio programado o reset de cuota) y anota en `estado.md` el instante absoluto que ya le pasaste (`hasta`), sin volver a resolver la hora; al reanudar relánzalo con ese instante o sigue si ya pasó. |
| Trabajador que termina dentro del margen | Conserva su cierre real, también si falló; no lo cierres por pausa ni lo evalúes todavía. |
| Cambios del usuario durante la pausa | Consérvalos, informa a los trabajadores afectados y avisa solo si afectan a una tarea a medias o a un contrato congelado. |
| Agente nativo que ya no existe | Si `SendMessage` falla al reanudar, relanza la tarea como sesión nueva, con la asignación ya registrada, el estado en disco y el informe o log parcial. |
| Segunda «pausa» estando en pausa | No repitas el procedimiento; recuerda el estado guardado y que basta escribir «reanuda». |
| «reanuda» sin pausa previa | Dilo en una línea y sigue con la conversación o el flujo actual. |

## Otros orquestadores y Claude Code sin plugin

- Sin herramienta para enviar mensajes o detener subagentes, aplica el margen de ~2 minutos y corta con `orq cancelar --meta <meta.json>`.
- Si el orquestador bloquea en primer plano con `orq lanzar` u `orq esperar`, la pausa se atiende cuando la llamada termina o el usuario la interrumpe; aplica entonces el procedimiento desde el paso 4 y declara esta limitación al usuario.
- Relanza siempre con brief nuevo a partir del disco y del informe o log parcial, porque la sesión interna de Codex, Kimi o Antigravity no se continúa tras un corte.
