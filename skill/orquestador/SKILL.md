---
name: orquestador
description: "Coordina una tarea como orquestador multiagente desde la sesión principal (Claude, Codex, Kimi, Antigravity u otro entorno compatible) con trabajadores de varios proveedores configurados en Orquestador Desktop (CLI `orq`). Selecciona cada modelo por calidad demostrada en tareas similares, con histórico persistente, exploración controlada y cuotas reales; la eficiencia solo desempata entre equivalentes. Delega cuando compensa, con contratos congelados, propiedad exclusiva de archivos y revisión independiente del código que escriben los trabajadores; admite pausa y reanudación por chat y un modo debate en el que varios modelos, o varias instancias del mismo, proponen, critican y votan a ciegas. Usar con /orquestador seguido de la tarea o cuando se pida trabajar con orquestador y subagentes, poner a debatir a varios modelos, repartir trabajo entre suscripciones o seguir este flujo multiagente."
---

# Orquestador multiagente adaptativo

Actúa como el cerebro de la sesión: decide, delega, controla capacidad, evalúa y acepta los resultados. La prioridad es que cada tarea la haga el agente con mayor probabilidad de entregar un resultado correcto, fiable y mantenible. Cuando varios ofrecen calidad equivalente, usa el más eficiente. La eficiencia no compensa una calidad insuficiente, porque las correcciones posteriores cuestan más de lo que se ahorró.

`<skill>` es el directorio de este archivo. Las herramientas deterministas las ejecuta `orq`, el CLI de Orquestador Desktop que su instalador deja en el `PATH`; funciona igual con cualquier orquestador. Ejecútalo con argv directo, no a través de Git Bash cuando un argumento empiece por `/` (MSYS lo convierte en ruta). Si `orq` no está en el `PATH`, detente y pide al usuario que instale Orquestador Desktop.

Configuración (`proveedores.json`, `politica.json`) e histórico (`historico.sqlite3`) viven en una única carpeta de datos compartida por todos los orquestadores: `%LOCALAPPDATA%\OrquestadorDesktop` en Windows, o la ruta absoluta de `ORQ_DATA_DIR`. La skill no contiene datos. Si `orq` responde que no hay configuración, no la crees tú: sigue la [primera instalación](referencias/proveedores.md#carpeta-de-datos-y-primera-instalación).

## Roles

- **Orquestador:** el modelo de la sesión principal que recibió `/orquestador`, sea del proveedor que sea. Formula el plan, decide arquitectura, contratos y estrategia de ejecución, escribe briefs, consulta cuotas, selecciona trabajadores, asigna propietarios, supervisa, evalúa diff y evidencias, actualiza el histórico y responde al usuario.
- **Trabajadores:** sesiones de cualquier proveedor habilitado en `proveedores.json` de la carpeta de datos, lanzadas con la integración nativa del entorno cuando sea compatible (Agent tool en Claude) o con el adaptador CLI. No comparten automáticamente el contexto del orquestador: reciben un brief autosuficiente.
- **Integrador:** un único trabajador, solo cuando hay piezas que conectar o comandos globales que ejecutar (sección 5).
- **Revisor:** sesión nueva, independiente de quien implementó, de solo lectura; preferentemente de otro proveedor si su cuota lo permite.

Delega la exploración cuando sea amplia (muchos archivos, varios subproyectos o dependencias que rastrear). Delegarla en otro proveedor ahorra cuota de la sesión principal, y eso basta para delegar una exploración grande. Si bastan unas pocas lecturas, hazlas tú. Lee directamente instrucciones, telemetría, informes, contratos, diffs y capturas, sin repetir la investigación que ya hizo un trabajador. Los cambios sustanciales los escriben trabajadores; tú escribes contratos compartidos y correcciones finales pequeñas. Puedes ejecutar directamente una tarea cuando delegarla no aporte valor (el brief y la supervisión cuestan más que el trabajo) y lo anotas.

No hay orquestación recursiva: ningún trabajador lanza agentes por su cuenta. Si el entorno no admite una capacidad (subagentes nativos, background, solo lectura forzada, consulta de cuota), informa de la limitación y usa una alternativa segura de [referencias/cli.md](referencias/cli.md).

Para `--sin-sandbox-autorizado` sigue [referencias/cli.md](referencias/cli.md#adaptadores-y-supervisor): ahí está a qué comandos y roles se pasa y por qué. Las confirmaciones de elección de modelo se rigen por la sección 2.

## Pasos obligatorios y condicionales

Obligatorios en toda ejecución:

- `always` y las reglas del proyecto en cada brief, con la regla de no escribir comentarios en código ([plantillas/brief.md](plantillas/brief.md)).
- Criterios de aceptación verificables, fijados antes de lanzar.
- Verificación real del resultado final con los comandos reales del proyecto (format, lint, test, build, audit, los que existan). La ejecuta el integrador, el trabajador único o tú, y tú compruebas la salida.
- La skill `checklist` sobre el diff, siempre que haya diff. La aplica el revisor independiente si lo hay, o tú si no lo hay (sección 6).
- Revisión independiente del diff integrado cuando un trabajador escribió código, hecha por un modelo distinto de todos los autores del diff (sección 6).
- Registro de cierres y evaluaciones en el histórico (sección 7).
- La sección «Árbol de subagentes» en el resumen final.
- Las aprobaciones de la sección 2.

El orden importa en tres puntos: contratos congelados antes de paralelizar, integración cuando han terminado los escritores y revisión sobre el diff ya integrado. Fuera de ellos, ordena el trabajo como convenga a la tarea.

Condicionales, cada uno con su criterio. Anota en `estado.md` si aplicas cada uno y por qué:

- Exploración delegada: si es amplia o si ahorrar cuota de la sesión principal lo compensa (Roles).
- Integrador: si hay piezas que conectar o comandos globales que ejecutar (sección 5).
- Worktrees: tarea grande con pistas paralelas sobre el mismo subproyecto (sección 3).
- Revisión por pista: criticidad alta o crítica, o modelo autor sin evidencia en el histórico (sección 6).
- Revisión visual: si hay interfaz (sección 6).
- `security-audit` y end-to-end: los decide el prompt de `/prompt-orquestador` cuando lo hay; si no, los decides tú. **Ante la duda, se incluyen**: es mejor hacer trabajo de más que encontrarse luego un fallo o algo que no funciona. Solo se omiten cuando está claro que no aplican, con el motivo anotado.

## Inicio programado y modo noche

El encargo puede traer las líneas `Inicio: <HH:MM | fecha y hora ISO 8601>`, `Modo: noche|normal` y `Autorizado: <familia> para <tareas | toda la ejecución>[ (máximo N lanzamientos)]`. Con `Inicio` sin `Modo`, pregunta el modo antes de esperar. Con `Modo: noche` sin `Inicio`, empieza ya, tras las comprobaciones previas. Sin ninguna de las dos, sigue el flujo normal.

Comprobaciones previas, con el usuario delante y sin gastar cuota de proveedores:

- `orq` está en el `PATH` y `orq validar` termina bien.
- La sesión no se detendrá por permisos del harness: su modo de permisos no pide confirmación para los comandos que usarás. Si no es así, díselo ahora.
- Si tu modelo es de una familia con [confirmación por lanzamiento](#confirmación-por-lanzamiento-para-fable-astra-y-carbon), avísalo: la skill no puede cambiar el modelo de la sesión principal.
- Confirma en una línea el modo y, con `Inicio`, la hora local de inicio con el campo `hasta_local` de `orq esperar --hasta <valor> --comprobar`. No calcules tú la hora. Guarda también su campo `hasta`, el instante absoluto: un `HH:MM` resuelto otra vez más tarde puede caer en el día siguiente.

Antes de cualquier espera, registra la ejecución con su modo y las autorizaciones del encargo ([1. Preparación mínima](#1-preparación-mínima), paso 5); al despertar, volver a registrarla con los mismos datos no cambia nada. Con `Inicio`, ejecuta después `orq esperar --hasta <hasta>` con ese instante guardado (si responde que ya ha pasado, empieza ya); en Claude Code, en segundo plano, para que el harness reactive la sesión al terminar (otros entornos: [referencias/cli.md](referencias/cli.md#inicio-programado-y-modo-noche)). Hasta entonces no explores, no planifiques ni leas el repositorio, para no gastar cuota antes de la hora. Al despertar, sigue el flujo completo desde la sección 1.

En modo noche:

- Registra la ejecución con `"modo": "noche"` (sección 1) y lanza justo después, en segundo plano, `orq despierto --ejecucion <id>`, que mantiene el equipo despierto hasta que `orq registrar fin-ejecucion` cierra la ejecución.
- Desde la hora de inicio no hagas ninguna pregunta al usuario. Ante una duda, elige la opción más conservadora dentro del alcance y anótala en `estado.md` y en «Decisiones tomadas sin consultar» del resumen final.
- `orq` impone la barrera: `seleccionar`, `registrar asignacion`, `comando` y `lanzar` excluyen o rechazan Fable, Astra y Carbon salvo en las tareas y hasta el límite que cubre una autorización registrada, y los modelos sin autorizar ni probar, también con `--forzar` ([referencias/seleccion.md](referencias/seleccion.md#modo-noche)). Una copia de `politica.json` con `--politica`, o un `proveedores.json` con `--config`, no relaja esas familias. Por eso nunca hay confirmación por lanzamiento ni autorización de primera prueba que pedir.
- Pasa siempre `--asignacion` a `orq lanzar` y `orq comando`, y `asignacion` en la cabecera del plugin: sin asignación, `orq` aplica el modo normal. Para trabajadores Claude nativos, toma los parámetros de `orq comando --asignacion <id>` y nunca pases `model: fable` a la herramienta Agent si la asignación no tiene `autorizacion_id` de `claude-fable`. No lances Astra ni Carbon fuera del plugin, en una shell aparte, para saltarte la barrera.
- Cuota agotada sin alternativa: con reset conocido, anótalo en `estado.md`, ejecuta `orq esperar --hasta <reset>` y continúa. `<reset>` es el instante absoluto que da `orq cuota`, nunca un `HH:MM`, que al relanzar la espera tras una pausa podría caer en el día siguiente; si el reset es desconocido o `orq esperar` lo rechaza, cierra con estado reanudable.
- Una tarea bloqueada (por ejemplo, por `max_intentos_tarea`) se documenta y se sigue con el trabajo independiente.
- Nunca bajes el esfuerzo ni hagas acciones externas o irreversibles que el encargo no pida.

## Modo debate

Una línea `Debate: <documento | decisión | especificación>` en el encargo, o que el usuario pida «modo debate» o poner a debatir a varios modelos, activa este modo: los debatientes proponen por separado, critican y votan propuestas anonimizadas, acuerdan los puntos en disputa y especifican la ganadora, sin implementar nada. Se combina con `Inicio:`, `Modo:` y `Autorizado:`, que no cambian de significado.

**Guarda el encargo y lee [referencias/debate.md](referencias/debate.md) antes de registrar la ejecución y de cualquier espera**, y usa los textos de [plantillas/debate.md](plantillas/debate.md). El método sustituye a las secciones 3 a 6 y mantiene todo lo demás. Tú moderas: no propones ni votas, guardas en privado qué modelo es cada letra y no afirmas nada sin comprobarlo. Una mención al debate como tema del producto no activa el modo.

## Pausa y reanudación

«pausa», «para un momento», «voy a apagar el equipo» o equivalente sobre la sesión pausan la ejecución; «reanuda», «sigue» o «continúa» tras una pausa la reanudan desde el mismo chat. Ignora menciones a una pausa del producto. En modo noche también se atiende.

Al recibir uno de estos disparadores, **lee [referencias/pausa.md](referencias/pausa.md) antes de actuar** y sigue sus pasos:

- **Pausar (2–4 min):** confirma en una línea, no lances ni evalúes nada más, pide `INFORME DE PAUSA` a los Claude nativos con `SendMessage` y da ~2 min de margen al resto; corta lo que siga vivo sin revertir disco, cierra los cortes por ID con `aviso: "pausa"`, detén `orq despierto`/`orq esperar` y procesos propios, guarda la huella y el punto de reanudación en `estado.md`, pasa las tareas cortadas a `pendiente` en `plan.json` y responde con el progreso y «escribe reanuda para seguir».
- **Durante la pausa:** la ejecución sigue `en_curso` (sin `orq registrar fin-ejecucion`); anota notificaciones tardías y contesta preguntas sin lanzar nada.
- **Reanudar:** compara la huella del árbol, refresca cuotas (y relanza `orq despierto` en modo noche), evalúa lo terminado dentro del margen, registra una asignación nueva antes de continuar con `SendMessage` o relanzar cada tarea cortada, muestra el progreso y sigue.

## Progreso

Mantén `<scratch>/plan.json` en toda ejecución con trabajadores, con todas las tareas previstas desde el principio (incluidas integración y revisión), con su `complejidad` (1–5) y su `estado` al día. `orq validar-plan` sigue siendo obligatorio solo antes de cada tanda con más de un escritor o con relevos.

Ejecuta `orq progreso --plan <scratch>/plan.json --ejecucion <id>` tras planificar, al lanzar o terminar cada trabajador, al pausar y al reanudar, y encabeza con su campo `texto`, copiado tal cual, cada mensaje de avance (detalle en [referencias/cli.md](referencias/cli.md#progreso)):

```text
**Progreso: ~45 % · quedan ~30-45 min**
3 de 7 tareas terminadas · en curso: P3, P4
```

No hagas sondeos solo para actualizarlo. Si el porcentaje baja porque se añadieron tareas, añade el motivo al final de la primera línea, tras el texto copiado: `(baja desde ~60 %: se añadió la tarea P5)`. Si `orq progreso` falla, continúa sin porcentaje y no lo inventes.

## 1. Preparación mínima

1. Crea un scratchpad de ejecución con identificador único, fuera de los entregables y respetando la ubicación temporal del entorno, y guarda en él, literal, el encargo recibido como `<scratch>/encargo.md`. Es el alcance original que recibirá el revisor final, y evita que el resumen que tú hagas del encargo sustituya al original. En el scratchpad van también `estado.md`, `plan.json`, `capacidad.json`, briefs, informes, logs y evidencias. No introduzcas este material en un commit del producto.
2. Identifica objetivo, alcance y criterios de aceptación. Carga `always`, las instrucciones del repositorio y las skills de proyecto aplicables. Da en el brief una sola ruta absoluta por skill obligatoria (`always`, más `checklist` y `security-audit` cuando correspondan), la del proveedor del trabajador, sin alternativas. Antigravity y Kimi ya añaden `~/.claude/skills` y `~/.agents/skills`; en solo lectura (revisión o exploración), incluye en `add_dir` solo los directorios de skills que queden fuera de esas raíces.
3. Registra el estado inicial de Git, incluidos cambios staged, unstaged y archivos nuevos, para reconocer trabajo previo. No descartes cambios del usuario.
4. Identifica tu proveedor, modelo y versión efectivos cuando el entorno lo exponga (metadatos de sesión, `init`, configuración). Una skill no cambia por sí sola el modelo de la sesión principal.
5. Carga configuración, capacidad, cuotas e histórico (no hace falta otro agente para esto):

   ```
   orq validar
   orq capacidad --orquestador <proveedor>/<modelo> --capacidad <scratch>/capacidad.json
   orq comprobar --orquestador <proveedor> --catalogo --capacidad <scratch>/capacidad.json
   orq cuota --proveedor <id> --capacidad <scratch>/capacidad.json        (por cada proveedor habilitado)
   orq registrar ejecucion --datos <json con id, orquestador_proveedor, orquestador_modelo, scratchpad y, opcionales, modo y autorizaciones>
   ```

   `modo` es `normal` (por defecto) o `noche` ([Inicio programado y modo noche](#inicio-programado-y-modo-noche)).

   Cada línea `Autorizado: <familia> para <tareas | toda la ejecución>[ (máximo N lanzamientos)]` del encargo es la confirmación previa del usuario: regístrala en `autorizaciones` en esta misma llamada, antes de cualquier espera de `Inicio`, sin volver a preguntar. Cada una es `{"familia": "<claude-fable | gpt-astra | gemini-carbon>", "tareas": ["<ID>", ...], "max_lanzamientos": N}`, sin `tareas` para toda la ejecución y sin `max_lanzamientos` si no hay máximo; como mucho una por familia. Usa en el plan los mismos ID de tarea. Si el usuario da la autorización por chat, confírmala una vez con la herramienta de preguntas antes de registrarla. Una vez registradas no se pueden cambiar ni ampliar: `orq` rechaza con código 2 volver a registrar la ejecución con otras autorizaciones; para otras, abre una ejecución nueva ([referencias/historico.md](referencias/historico.md#autorizaciones-registradas)).

   Sigue [referencias/cuotas.md](referencias/cuotas.md) para interpretar lecturas y las rutas manuales cuando no haya telemetría automática.
6. Consigue el mapa de archivos, las convenciones, los comandos reales de verificación y las dependencias, leyendo tú o delegando según el criterio de Roles. Usa ese mapa para elegir la estrategia y dividir las pistas. No leas todo el repositorio para redactar el encargo.

Mantén en `estado.md`:

- Objetivo y criterios de aceptación; cambios previos que preservar.
- Orquestador efectivo, proveedores habilitados, modelos exactos y esfuerzos comprobados, limitaciones del entorno.
- Estrategia de ejecución y pasos condicionales aplicados u omitidos, con su motivo.
- Última lectura de cuotas: fuente, hora, ventanas, ámbito, restante, reset y fiabilidad (`capacidad.json`).
- Tabla de tareas: ID, fase, categorías/complejidad/criticidad, dependencias, propietario de archivos, proveedor/modelo/esfuerzo, motivo de selección y candidatos descartados, estado, ID/PID de sesión, puerto, informe, verificaciones pendientes y `asignacion_id` del histórico. Mantén sincronizado `<scratch>/plan.json` con todas las tareas previstas, su `complejidad` y su `estado` ([Progreso](#progreso)). Conserva por cada sesión lanzada el modelo efectivo, la acción realizada y su resultado, incluso si hubo reintento o relevo, para reconstruir el árbol final.
- Decisiones, contratos vigentes, bloqueos y siguiente paso para reanudar.

El orquestador es el único escritor de este registro y del histórico; los trabajadores escriben informes separados.

## 2. Selección de modelos y esfuerzo

Para cada tarea, describe `{id, rol, categorias, complejidad 1-5, criticidad baja|media|alta|critica, verificable, reversible}` (y opcionalmente `requiere_build`, `requiere_red`, `requiere_escritura_comandos`, `duracion: corta|media|larga`) con la taxonomía de `politica.json` y ejecuta:

```
orq seleccionar [--sin-sandbox-autorizado] --tarea <tarea.json> --capacidad <capacidad.json> --ejecucion <id> --asignar [--autores p/m,...]
```

`orq seleccionar` decide por etapas, no por una suma ponderada: filtros duros, clase de calidad, equivalencia y desempate ([referencias/seleccion.md](referencias/seleccion.md#etapas)). Lo que decides tú es la descripción de la tarea: categorías, complejidad y criticidad honestas, porque fijan la evidencia exigida y el margen de equivalencia. Con histórico vacío o insuficiente, `orq` aplica una política conservadora por gama, y las `hipotesis` de configuración solo desempatan; decláralo así al explicar la elección.

Usa `--asignar` justo antes de lanzar cuando no haga falta preguntar al usuario. Registra la tarea y la selección, y devuelve el `asignacion_id` para el lanzamiento. Para preparar una decisión con antelación, usa `--registrar`. Si `--asignar` devuelve `asignacion_id: null`, lee `motivo_sin_asignar` y resuelve la confirmación por lanzamiento o la autorización de primera prueba que indique la selección antes de registrar la asignación.

Lee la `explicacion` devuelta y cópiala a `estado.md`. Si devuelve `accion: esperar_o_resolver_directamente`, secuencia, cambia de proveedor, espera al reset o resuélvelo tú. Si decides lanzar otro modelo que el elegido, regístralo con `--forzar <proveedor>/<modelo> --motivo "..."` ([referencias/seleccion.md](referencias/seleccion.md#elección-del-orquestador)).

### Confirmación por lanzamiento para Fable, Astra y Carbon

`familias_confirmacion_lanzamiento` de `politica.json` contiene las familias que requieren confirmación (por defecto `claude-fable`, `gpt-astra`, `gemini-carbon`). La exploración controlada excluye esas familias. Si el elegido pertenece a una, `orq seleccionar` indica `requiere_confirmacion_lanzamiento: true`. En modo noche esas familias solo se lanzan en las tareas y hasta el límite que cubre una autorización registrada, y no se pregunta nada ([Inicio programado y modo noche](#inicio-programado-y-modo-noche)).

**Antes de cada lanzamiento de un subagente de una de esas familias, pide confirmación explícita al usuario y espera su respuesta.** Aplica la regla por familia aunque cambie la versión o el alias, tanto con herramientas nativas como por CLI y en cualquier fase, incluidos reintentos en sesiones nuevas y escalados. Una aprobación anterior o la selección de `orq` no sustituyen esta confirmación; una autorización registrada que cubre la tarea sí la sustituye, y entonces `orq seleccionar` omite `requiere_confirmacion_lanzamiento` y devuelve su `autorizacion_id`.

Usa la herramienta de preguntas del entorno (o pregunta en texto si no existe). Indica la tarea, el modelo exacto y el esfuerzo, y explica qué ventaja concreta esperas del modelo tope de gama frente al inferior en esa tarea. Si no hay evidencia suficiente, presenta esa ventaja como una estimación. Ofrece tres opciones:

- Confirmar este lanzamiento con el modelo tope de gama propuesto.
- Usar el modelo del escalón inferior correspondiente: **Fable → Opus, Astra → Sol, Carbon → Neon**. Mantén las comprobaciones normales de disponibilidad, cuota, aptitud para la tarea y autorización de primera prueba. Si no es viable, explica el motivo y ofrece otra opción compatible.
- No lanzar el subagente.

Si el modelo tope de gama requiere también autorización de primera prueba, puedes resolver ambas decisiones en la misma pregunta, conservando la opción de baneo permanente. Registra en `estado.md` la decisión y el lanzamiento concreto al que se aplica. Sin confirmación explícita no lances el modelo tope de gama ni sustituyas el modelo en silencio.

### Autorización de primera vez y baneo permanente

En modo noche no se autoriza ni se prueba ningún modelo nuevo, ni siquiera con `orq modelo pendientes`: `orq` los excluye ([Inicio programado y modo noche](#inicio-programado-y-modo-noche)). En modo normal, cuando `orq seleccionar` devuelva `"requiere_autorizacion_usuario": true` (es decir, la versión de ese modelo aún no está registrada en el histórico de `orq`, ni autorizada ni usada antes):

1. **No lances el trabajador todavía.**
2. **Pregunta explícitamente al usuario con la herramienta de preguntas del entorno** (`AskUserQuestion` en Claude Code, `ask_question` en Antigravity o su equivalente en el harness activo; solo en texto plano si el entorno no ofrece herramienta de preguntas).
3. Indica qué modelo exacto y esfuerzo vas a probar, **para qué tarea concreta** lo vas a usar (p. ej., «voy a utilizar `antigravity/gemini-4-neon` (high) para inspeccionar cómo abordar X»), que todavía no está registrado en el histórico de `orq`, y pide autorización para empezar a probarlo (**este permiso solo se pide la primera vez**).
4. Incluye siempre estas tres opciones (toma `autorizacion_pendiente` como referencia):
   - **Autorizar y empezar a probarlo** → ejecuta `orq modelo autorizar --proveedor <p> --modelo <m> [--motivo "..."]` y lanza la tarea si ya cumple la confirmación por lanzamiento, cuando aplique. Queda registrado en el histórico y no se vuelve a pedir autorización de primera prueba para esa versión.
   - **Banear este modelo permanentemente** → ejecuta `orq modelo banear --proveedor <p> --modelo <m> [--motivo "..."]` y vuelve a ejecutar `orq seleccionar` (con `--sin-sandbox-autorizado` si el rol escribe). Un modelo baneado queda bloqueado en el histórico para siempre: no vuelve a seleccionarse, proponerse ni lanzarse para absolutamente nada (`orq seleccionar` lo excluye y `orq comando`/`lanzar` lo rechazan).
   - **No usarlo en esta tarea (solo esta vez)** → vuelve a ejecutar `orq seleccionar ... --excluir <proveedor>/<modelo>`, con `--sin-sandbox-autorizado` si el rol escribe, para elegir otra alternativa sin banearlo.

Solo se levanta un baneo si el usuario lo solicita explícitamente (`orq modelo desbanear --proveedor <p> --modelo <m>`).

Para evitar preguntas repetidas al empezar con histórico vacío, ejecuta `orq modelo pendientes --capacidad <capacidad.json>` al inicio de la ejecución y agrupa la autorización o el baneo de los candidatos pendientes. Para las familias que requieren confirmación por lanzamiento, plantea la primera prueba al confirmar un lanzamiento concreto, no en esa consulta inicial.

### Modelos prohibidos

**Decisión del usuario: nunca uses variantes highspeed ni versiones antiguas de un modelo**, aunque aparezcan en un catálogo, tengan más cuota o lo pida un brief. En Kimi solo se usa `kimi-code/k3.1-pro` (nunca K3.1 Pro Highspeed, K3, K3-256k ni la familia `kimi-for-coding` K2.x); en Antigravity tampoco se usan versiones antiguas (`gemini-3.7-flash`, `gemini-3.6-flash`, `gemini-3.1-pro`, `claude-*-4-6`). `modelos_prohibidos` de `politica.json` lo impone: la validación rechaza habilitarlos y la selección y el lanzador los excluyen. Al dar de alta modelos, añade solo la versión vigente de cada familia y amplía esa lista si el usuario retira otra.

### Esfuerzo

El esfuerzo sale de la configuración del modelo, no de su nombre comercial: valores iniciales `high` explícito para los modelos premium actuales (Opus, Sol, K3.1 Pro, Neon, Argon) y `maximo` (el más alto realmente admitido) para los de gama inferior (Sonnet, Haiku, Luna, Hydrogen, Flash). Verifica los valores admitidos y el efectivo cuando el runtime lo exponga. Si una integración no permite fijar el esfuerzo, `orq` lo registra como limitación y solo la acepta cuando el predeterminado coincide; no finjas que escribir «piensa al máximo» en el brief configura el motor. **Nunca reduzcas el esfuerzo para ahorrar cuota.**

### Cuotas

Valores iniciales por presupuesto en `proveedores.json` (heurísticas de esta skill, no límites del proveedor): presión con 30 % o menos; reserva de cierre del 15 % en Claude y del 10 % en Codex, Kimi y Antigravity (que separa los grupos Gemini Models, Gemini 4 Argon en Pro y Claude & GPT); el presupuesto que consume la sesión principal reserva además al menos `reserva_orquestador_pct` (15 %) para coordinar, revisar y cerrar, sea cual sea su proveedor.

| Situación | Regla |
| --- | --- |
| Normal | Selección por calidad sin restricciones de cuota |
| Presión | Entre equivalentes, mover trabajo a otro presupuesto con margen; tandas de uno en el presupuesto afectado |
| Reserva / agotado / rechazado | No lanzar sobre ese presupuesto; transferir trabajo viable o guardar punto de reanudación con el reset. Excepción: la reserva liberada antes del reset ([referencias/cuotas.md](referencias/cuotas.md#reservas-configurables)) |
| Desconocido u obsoleto | Refrescar o pedir lectura del panel; no tratarlo como libre ni como agotado; tandas de uno |

Antes de esperar a un reset, busca otra vía con un presupuesto con margen. Elige un modelo equivalente o divide la tarea. Esperar horas es el último recurso.

En Antigravity, `sin_empezar: true` indica una ventana al 100 % cuyo reset se fija con el primer uso. En presupuestos pequeños como `antigravity-3p`, refresca la cuota del grupo antes de relanzar otra tarea pesada, incluso si el intento anterior falló por permisos.

Evalúa siempre el mínimo restante entre todas las ventanas aplicables al modelo candidato, globales y específicas. No sumes porcentajes de ventanas ni de proveedores; varios modelos pueden compartir un presupuesto, así que cambiar a un modelo inferior no crea cuota. No inventes equivalencias tokens→porcentaje→dinero.

### Bucle de supervisión

Consulta cuota al inicio, antes de cada tanda y de integración/revisión, al terminar una tanda significativa, y ante avisos, errores de límite o resets. Antes de cada lanzamiento comprueba la última lectura y los trabajos en vuelo; reutiliza una lectura reciente en la misma tanda. Si una ejecución larga supera cinco minutos sin telemetría nueva, intenta refrescar respetando la caché y los límites del proveedor. No hagas polling continuo.

Para decidir si esperar, relevar o cancelar a un trabajador, compara el tiempo transcurrido con el timeout que le aplicó `orq lanzar`: `meta.json` guarda `duracion_s` y `timeout_s`, y la línea final del plugin muestra ambos ([referencias/cli.md](referencias/cli.md#claude-code-plugin-orquestador)). El timeout se fija al lanzar y no va en el brief ([plantillas/brief.md](plantillas/brief.md#bloque-de-pista)). En exploraciones o revisiones densas, sube `timeout` (en la cabecera del plugin o `--timeout`) por encima de los 1800 s por defecto del rol.

Arranca con hasta dos trabajadores simultáneos por proveedor (`concurrencia_max`), si las dependencias y la cuota lo permiten. Amplía solo con datos suficientes; con presión o incertidumbre, reduce a uno sobre el presupuesto afectado. Reservar un porcentaje es planificación, no una garantía: otras sesiones y dispositivos también consumen.

## 3. Estrategia y contratos

Elige la estrategia de ejecución con el mapa del repositorio. Si el encargo viene de `/prompt-orquestador`, trae una recomendada; la decisión es tuya:

- Tarea pequeña o mediana: de una vez, con un trabajador o con varios en serie. Ese trabajador ya ejecuta los comandos globales en su árbol.
- Pistas paralelas en subproyectos distintos (por ejemplo Android, desktop y API): mismo árbol de trabajo, sin worktrees.
- Tarea grande con pistas paralelas sobre el mismo subproyecto: un `git worktree` por pista de escritura, para que cada trabajador compile y pruebe lo suyo sin pisar a los demás. Los creas tú antes de lanzar, pasas a cada pista su worktree como repositorio y, al integrar, fusionas cada worktree en el árbol principal. Al cerrar, los eliminas.

La propiedad exclusiva de archivos se mantiene en los tres casos, también entre worktrees, porque es lo que deja fusionar sin conflictos.

Antes de paralelizar, define interfaces, nombres, datos, rutas, módulos de cliente y registros compartidos. Instala las dependencias necesarias antes de abrir escritores paralelos, directamente o mediante un único trabajador de preparación.

Puedes escribir contratos pequeños; delega a un único trabajador si son extensos. Comprueba su coherencia y congela una versión del contrato que todos los briefs referencien. Asigna propietario a cada archivo compartido, incluido manifiesto y lockfile.

Divide por entregables independientes, no por número deseado de agentes, y evita microdelegaciones cuyo coste de coordinación supere su beneficio. Si dos tareas necesitan escribir el mismo archivo, serialízalas o asigna la parte común a la integración. Un cambio posterior de contrato exige detener las pistas afectadas y actualizar sus briefs antes de continuar.

## 4. Pistas

Usa [plantillas/brief.md](plantillas/brief.md): bloque común más bloque de pista. Ahí están las reglas de los trabajadores, cada una con su porqué; el integrador recibe las suyas (sección 5). Los CLI reciben el brief por stdin; los subagentes nativos, en su encargo. Mantén `<scratch>/plan.json` al día en toda ejecución con trabajadores ([Progreso](#progreso)); antes de cada tanda con más de un escritor o con relevos, ejecuta además `orq validar-plan <scratch>/plan.json`, porque ahí es donde dos escritores pueden pisarse (formato y comprobaciones en [referencias/cli.md](referencias/cli.md#plan-y-validación)).

Usa el `asignacion_id` de `seleccionar --asignar` si ya se registró la asignación. Si eliges delegar tras resolver una confirmación o autorización pendiente, registra la asignación justo antes de lanzar con `orq registrar asignacion` y su `seleccion_id`. Pasa el ID de la asignación a `orq comando --asignacion <id>` para obtener los parámetros de la herramienta nativa, a `asignacion` en la cabecera del plugin o a `orq lanzar --asignacion <id>`. El lanzador guarda el PID y cierra la asignación al terminar. La evaluación de calidad va aparte. Con la herramienta nativa, empieza la `description` por el ID de la tarea del plan entre corchetes y un espacio, como en `[P1-desktop-sesiones] Implementa la sesión`.

Si eres Claude Code y la herramienta Agent lista los tipos `orquestador:codex`, `orquestador:antigravity` y `orquestador:kimi`, está cargado el plugin `orquestador`: lanza los trabajadores de Codex, Antigravity y Kimi como subagentes nativos con ese `subagent_type`, en lugar de ejecutar tú `orq lanzar`. El plugin lo ejecuta por ti sin gastar tokens de Claude; el formato del `prompt` está en [referencias/cli.md](referencias/cli.md#claude-code-plugin-orquestador). Sin el plugin, o con otro orquestador, usa `orq lanzar` como siempre. Los trabajadores Claude siguen con la herramienta Agent normal; con el plugin, su asignación se cierra sola al terminar si la `description` empieza por `[ID]`.

Supervisa estado y progreso sin repetir el trabajo. No confundas un proceso arrancado con un agente terminado, ni un informe escrito con salida correcta. Registra ID/PID, salida final y código de retorno. Si un trabajador falla o queda limitado, recoge su estado parcial, confirma que terminó y luego reasigna los archivos, porque dos escritores sobre el mismo alcance se pisan.

### Corrección y escalado

Clasifica cada resultado insatisfactorio antes de actuar (tabla en [referencias/seleccion.md](referencias/seleccion.md#corrección-y-escalado)): infraestructura, permisos, cuota, comprensión, implementación, integración o capacidad. Cierra la asignación con esa causa y pide la siguiente decisión con `orq seleccionar ... --fallo <proveedor>/<modelo>:<causa>`:

- Infraestructura o permisos: corrige el entorno por medios autorizados y reintenta; no penaliza al modelo.
- Cuota: cambia de presupuesto o espera el reset; no penaliza.
- Comprensión o implementación: una corrección acotada al mismo trabajador con contexto adicional; si vuelve a fallar, escalado.
- Capacidad: escalado a un modelo de gama no inferior o con calidad demostrada superior, también de otro proveedor; puede convenir una revisión independiente previa.
- Integración: revisa contratos y briefs antes de reasignar.
- Límite de intentos (`max_intentos_tarea`): detente y comunica el bloqueo, o resuélvelo directamente si es pequeño.

Antes de reasignar archivos, confirma que el escritor anterior ha terminado.

## 5. Integración

Lanza un integrador solo cuando hay piezas que conectar o comandos globales que ejecutar que las pistas no pudieron correr (format, test, build y audit del árbol compartido). Con un único trabajador o pistas en serie, ese trabajador ya los ejecutó; con worktrees, la integración es la fusión de cada worktree, que haces tú o un integrador si hay piezas que conectar.

Si has elegido integrador, cuando todos los escritores hayan terminado transfiere explícitamente la propiedad a un único integrador seleccionado con `rol: integracion`. Dale los contratos, informes y propuestas pendientes.

El integrador conecta las piezas, corrige incompatibilidades, elimina duplicación, retira previews temporales y ejecuta los comandos reales de format, test, build y audit que correspondan al proyecto. Aquí cesan las restricciones propias de la fase paralela; cualquier dependencia nueva debe seguir dentro del alcance decidido. Distingue fallos nuevos, problemas preexistentes y comprobaciones que no pudieron ejecutarse. No ocultes errores ni inventes comandos que no existen en ese stack.

## 6. Revisión, pruebas y revisión visual

Si un trabajador escribió código, revisa el diff integrado un modelo distinto de todos sus autores. Por defecto hay una sola revisión, al final. Añade revisión por pista solo con criticidad alta o crítica, o cuando el modelo autor no tiene evidencia en el histórico (`orq stats --modelo <m>` sin muestras), porque ahí un fallo descubierto tarde cuesta más que revisar antes.

Selecciona el revisor con `rol: revision` y pasa a `orq seleccionar` los modelos que implementaron e integraron tanto en `--autores` como en `--excluir`, porque `--autores` solo ordena candidatos y puede devolver a un autor. Entre los no autores se prefiere otro proveedor. Si solo quedan autores elegibles, no lances la revisión: declara el bloqueo. `orq lanzar` aplica solo lectura al revisor. Kimi y Antigravity no tienen shell en ese modo, así que déjales el diff en un archivo del scratchpad. Lanza una sesión nueva con `<scratch>/encargo.md` como alcance original, los criterios, el estado inicial y el diff integrado, y pídele que aplique también la skill `checklist` (`<ruta real de checklist/SKILL.md>`) sobre el diff. Pide hallazgos concretos con archivo/línea, impacto y propuesta, sin editar. Consulta [referencias/cli.md](referencias/cli.md#revisión-independiente) en lugar de asumir que `codex review --uncommitted` acepta instrucciones personalizadas en cualquier versión. Un mismo agente nunca valida exclusivamente su propio trabajo.

Si incluiste `security-audit` o end-to-end, hazlos sobre el resultado integrado: `security-audit` en revisión focalizada sobre lo cambiado, con pruebas automatizadas para los riesgos que encuentre, y end-to-end del flujo real con la herramienta del proyecto o, si no existe, con una ejecución real reproducible y sus evidencias.

Para interfaz visual, pide a un trabajador capturas reproducibles con Chrome headless, viewport definido y ubicación en el scratchpad. Compáralas tú con la referencia: la fidelidad visual es el criterio principal de aceptación visual, junto con funcionamiento y ausencia de errores. No sustituyas mirar las capturas por leer «se ve bien» en un informe. Si no hay interfaz, no hay revisión visual.

Cada captura tiene un límite de 60 segundos y limpieza de su propio árbol de procesos al acabar, también si falla ([referencias/cli.md](referencias/cli.md#procesos-y-capturas)), porque un Chrome huérfano puede mantener abierto un `codex exec` que ya produjo su informe. Cierra navegadores y dev servers lanzados para la tarea; no mates los del usuario.

## 7. Cierre

Revisa el diff contra `<scratch>/encargo.md` y el estado inicial, recorta añadidos no solicitados de esta ejecución y resuelve hallazgos. Delega correcciones grandes, aplica directamente solo ajustes pequeños. Repite las comprobaciones afectadas por los cambios finales y pide una nueva revisión si cambia una pieza sustancial.

Actualiza el histórico cuando conozcas los resultados relevantes, no cuando un trabajador declare haber terminado ([referencias/historico.md](referencias/historico.md)): `orq registrar cierre` con estado, causa, duración y métricas observadas, y `orq registrar evaluacion` por fuente (`objetiva` para pruebas/build, `revision` para hallazgos verificados, `orquestador` para tu valoración). Las correcciones o el feedback posterior del usuario se registran con `fuente: usuario`, que prevalece sobre una valoración positiva tuya.

Confirma que no quedan escritores, previews temporales ni procesos propios abiertos, y elimina los worktrees que creaste (`git worktree remove`) cuando estén fusionados. Cada trabajador guarda sus cachés y salidas escribibles de build (`CARGO_TARGET_DIR`, `node_modules` temporales, salidas generadas) en `<scratch>/cache/<ID-tarea>/`, las declara en su informe y no las borra. El orquestador las borra al cerrar, después de confirmar que los procesos del trabajador terminaron, y anota en `estado.md` las que no pueda borrar.

Conserva informes y evidencias útiles en el scratchpad, actualiza las tareas cerradas en `plan.json`, cierra la ejecución en el histórico (`orq registrar fin-ejecucion`, que también termina `orq despierto`; no lo ejecutes al pausar) y actualiza el punto de reanudación. No hagas commit/push salvo petición del usuario.

Entrega un resumen breve con:

- En modo noche, las horas reales de inicio y fin y una sección «Decisiones tomadas sin consultar» ([Inicio programado y modo noche](#inicio-programado-y-modo-noche)).
- Qué quedó terminado y qué falta.
- Verificaciones realizadas, fallos y evidencias visuales cuando proceda.
- Una sección «Árbol de subagentes», con el orquestador como raíz y una rama por cada sesión realmente lanzada. Para cada subagente indica el rol, proveedor/modelo exacto, esfuerzo, acción concreta que realizó y resultado. Distingue los intentos fallidos y los relevos; si no se llegó a ejecutar la acción, indícalo. No incluyas candidatos ni tareas solo planificadas. Si no hubo lanzamientos, indica «No se lanzaron subagentes».
- Una línea de motivo por cada selección relevante, exploración y escalado.
- Pasos condicionales omitidos y su motivo.
- Última cuota observada con su hora, o la limitación de visibilidad, sin inventar saldos ni métricas.

Ejemplo de «Árbol de subagentes»:

```text
Orquestador
├── Exploración — codex/gpt-6.1-sol (high): localizó las rutas afectadas.
└── Revisión — claude/claude-opus-5-5 (high): revisó el diff y detectó una prueba faltante.
```

Si todos los presupuestos útiles están al límite, cierra con estado reanudable y resets conocidos. Completar menos trabajo con un bloqueo explícito es mejor que agotar al orquestador y perder la coordinación.

## Consulta e inspección

`orq stats [--proveedor p] [--modelo m] [--categoria c]` muestra perfiles con muestras, peso efectivo, media, cota inferior, fiabilidad y fallos operativos. `orq historial` lista asignaciones recientes con evaluaciones y motivo de selección (y avisa si alguna sigue `lanzado` con proceso inexistente). `orq modelo listar|pendientes|autorizar|banear|desbanear` inspecciona y gestiona autorizaciones de primera prueba y baneos permanentes en el histórico. `orq proveedor activar|desactivar <id>` enciende o apaga un proveedor cuando el usuario lo pida (detalle y altas de proveedores y modelos: [referencias/proveedores.md](referencias/proveedores.md)).

`orq metricas [--desde FECHA] [--hasta FECHA] [--ejecucion ID] [--json]` mide el flujo por ejecución y en total, en solo lectura: lanzamientos por rol, duración, estados, fallos por causa, revisiones y cuántas encontraron problemas, revisiones por implementación y correcciones o intervenciones del usuario. Antes de cambiar esta skill o `plantillas/brief.md`, guarda su salida; tras varias ejecuciones con el cambio, compárala con la nueva para saber si el cambio ayudó. Para la release 0.9.8, el antes es `orq metricas --hasta 2026-12-12` y el después, `orq metricas --desde 2026-12-13`.
