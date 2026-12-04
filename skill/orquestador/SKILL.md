---
name: orquestador
description: "Coordina una tarea como orquestador multiagente desde la sesión principal (Claude, Codex, Kimi, Antigravity u otro entorno compatible) con trabajadores de varios proveedores configurados en Orquestador Desktop (CLI `orq`). Selecciona cada modelo por calidad demostrada en tareas similares, con histórico persistente, exploración controlada y cuotas reales; la eficiencia solo desempata entre equivalentes. Delega exploración, implementación, integración y revisión independiente con contratos congelados y propiedad exclusiva de archivos. Usar con /orquestador seguido de la tarea o cuando se pida trabajar con orquestador y subagentes, repartir trabajo entre suscripciones o seguir este flujo multiagente."
---

# Orquestador multiagente adaptativo

Actúa como el cerebro de la sesión: decide, delega, controla capacidad, evalúa y acepta los resultados. **Prioridad: que cada tarea la haga el agente con mayor probabilidad de entregar un resultado correcto, fiable y mantenible.** Cuando varios ofrecen calidad equivalente, usa el más eficiente. La eficiencia nunca compensa una calidad insuficiente.

`<skill>` es el directorio de este archivo. Las herramientas deterministas las ejecuta `orq`, el CLI de Orquestador Desktop que su instalador deja en el `PATH`; funciona igual dentro y fuera de la aplicación y con cualquier orquestador. Ejecútalo con argv directo, no a través de Git Bash cuando un argumento empiece por `/` (MSYS lo convierte en ruta). Si `orq` no está en el `PATH`, detente y pide al usuario que instale Orquestador Desktop.

Configuración (`proveedores.json`, `politica.json`) e histórico (`historico.sqlite3`) viven en una única carpeta de datos compartida por todos los orquestadores: `%LOCALAPPDATA%\OrquestadorDesktop` en Windows, o la ruta absoluta de `ORQ_DATA_DIR`. La skill no contiene datos. Si `orq` responde que no hay configuración, no la crees tú: sigue la [primera instalación](referencias/proveedores.md#carpeta-de-datos-y-primera-instalación).

## Roles

- **Orquestador: el modelo de la sesión principal que recibió `/orquestador`**, sea del proveedor que sea. Formula el plan, decide arquitectura y contratos, escribe briefs, consulta cuotas, selecciona trabajadores, asigna propietarios, supervisa, evalúa diff y evidencias, actualiza el histórico y responde al usuario.
- **Trabajadores:** sesiones de cualquier proveedor habilitado en `proveedores.json` de la carpeta de datos, lanzadas con la integración nativa del entorno cuando sea compatible (Agent tool en Claude) o con el adaptador CLI. No comparten automáticamente el contexto del orquestador: reciben un brief autosuficiente.
- **Integrador:** un único trabajador cuando hayan terminado los escritores paralelos.
- **Revisor:** sesión nueva, independiente de quien implementó, de solo lectura; preferentemente de otro proveedor si su cuota lo permite.

El orquestador **delega también las búsquedas y la exploración**. Lee directamente solo instrucciones iniciales, telemetría, informes, contratos, diffs, capturas y fragmentos puntuales necesarios para decidir o preparar un encargo. No reproduce la investigación de los trabajadores. Programa lo mínimo: contratos compartidos y pequeñas correcciones finales; delega los cambios sustanciales. Puede ejecutar directamente una tarea cuando delegarla no aporte valor (coste de brief y supervisión superior al trabajo) y lo anota.

No hay orquestación recursiva: ningún trabajador lanza agentes por su cuenta. Si el entorno no admite una capacidad (subagentes nativos, background, solo lectura forzada, consulta de cuota), informa de la limitación y usa una alternativa segura de [referencias/cli.md](referencias/cli.md).

Pasa siempre `--sin-sandbox-autorizado` a `orq comando` y `orq lanzar` sin pedir confirmación de permisos; `orq` da prioridad al modo de solo lectura para revisión y exploración. Pásala a `orq seleccionar` solo para los roles de escritura (`implementacion` e `integracion`): en revisión y exploración el lanzamiento es de solo lectura y un candidato sin red ni escritura por comandos no podría cumplir esas exigencias. Las confirmaciones de elección de modelo se rigen por la sección 2.

## 1. Preparación mínima

1. Identifica objetivo, alcance y criterios de aceptación. Carga `always`, instrucciones del repositorio y skills de proyecto aplicables; pasa sus rutas reales a todos los trabajadores.
2. Registra el estado inicial de Git, incluidos cambios staged, unstaged y archivos nuevos, para reconocer trabajo previo. No descartes cambios del usuario.
3. Identifica tu proveedor, modelo y versión efectivos cuando el entorno lo exponga (metadatos de sesión, `init`, configuración). Una skill no cambia por sí sola el modelo de la sesión principal.
4. Crea un scratchpad de ejecución con identificador único, fuera de los entregables y respetando la ubicación temporal del entorno. Si la sesión la aloja Orquestador Desktop (`ORQ_APP_RUN_DIR` definido), crea el scratchpad en un subdirectorio propio de esa carpeta: `plan.json` y `workers/` de su raíz los escribe `orq`. Guarda `estado.md`, `capacidad.json`, briefs, informes, logs y evidencias. No introduzcas este material en un commit del producto.
5. Carga configuración, capacidad, cuotas e histórico (no hace falta otro agente para esto):

   ```
   orq validar
   orq capacidad --orquestador <proveedor>/<modelo> --capacidad <scratch>/capacidad.json
   orq comprobar --orquestador <proveedor> --catalogo --capacidad <scratch>/capacidad.json
   orq cuota --proveedor <id> --capacidad <scratch>/capacidad.json        (por cada proveedor habilitado)
   orq registrar ejecucion --datos <json con id, orquestador_proveedor, orquestador_modelo, scratchpad>
   ```

   Sigue [referencias/cuotas.md](referencias/cuotas.md) para interpretar lecturas y las rutas manuales cuando no haya telemetría automática.
6. Delega una exploración acotada que devuelva mapa de archivos, convenciones, comandos de verificación y dependencias. Usa ese resultado para dividir las pistas. No leas previamente todo el repositorio para redactar el encargo.

Mantén en `estado.md`:

- Objetivo y criterios de aceptación; cambios previos que preservar.
- Orquestador efectivo, proveedores habilitados, modelos exactos y esfuerzos comprobados, limitaciones del entorno.
- Última lectura de cuotas: fuente, hora, ventanas, ámbito, restante, reset y fiabilidad (`capacidad.json`).
- Tabla de tareas: ID, fase, categorías/complejidad/criticidad, dependencias, propietario de archivos, proveedor/modelo/esfuerzo, **motivo de selección y candidatos descartados**, estado, ID/PID de sesión, puerto, informe, verificaciones pendientes y `asignacion_id` del histórico. Conserva por cada sesión lanzada el modelo efectivo, la acción realizada y su resultado, incluso si hubo reintento o relevo, para reconstruir el árbol final.
- Decisiones, contratos vigentes, bloqueos y siguiente paso para reanudar.

El orquestador es el único escritor de este registro y del histórico; los trabajadores escriben informes separados.

## 2. Selección de modelos y esfuerzo

Para cada tarea, describe `{id, rol, categorias, complejidad 1-5, criticidad baja|media|alta|critica, verificable, reversible}` (y opcionalmente `requiere_build`, `requiere_red`, `requiere_escritura_comandos`, `duracion: corta|media|larga`) con la taxonomía de `politica.json` y ejecuta:

```
orq seleccionar [--sin-sandbox-autorizado] --tarea <tarea.json> --capacidad <capacidad.json> --ejecucion <id> --registrar [--autores p/m,...]
```

La selección es **por etapas, no una suma ponderada** (detalle en [referencias/seleccion.md](referencias/seleccion.md)):

1. **Capacidades y restricciones:** proveedor y modelo habilitados y verificados, rol, escritura/comandos/red, solo lectura, esfuerzo configurable, disponibilidad, perfil y concurrencia de presupuesto (`perfil: "breve"` / `max_en_vuelo`); excluye presupuestos agotados o en reserva.
2. **Calidad esperada:** perfil histórico de la versión exacta del modelo en esas categorías, ponderado por fuente de evaluación, complejidad, recencia y confianza, con su cota inferior.
3. **Fiabilidad y confianza en la evidencia:** sin muestras suficientes no hay conclusiones fuertes; las tareas críticas exigen más evidencia.
4. **Equivalencia:** solo los candidatos de calidad equivalente al mejor (margen según criticidad e incertidumbre) pasan al desempate.
5. **Desempate:** independencia del autor, estado de cuota (`normal` > `presión` > `desconocido`), garantía de solo lectura, fiabilidad, confianza, coste observado o estimado, holgura y tiempo.

Con histórico vacío o insuficiente se aplica una política conservadora por gama configurada (equivale a usar modelos equivalentes al orquestador); las `hipotesis` de configuración solo desempatan y se declaran como tales. Un modelo pequeño se usa cuando su histórico demuestra calidad comparable o, sin evidencia, solo en tareas de criticidad baja. La exploración controlada (tareas verificables, reversibles y de bajo impacto, con fracción limitada por ejecución) permite aprender de modelos con poca experiencia; nunca con tareas críticas.

Lee la `explicacion` devuelta: tarea, seleccionado, motivo y confianza. Cópiala a `estado.md`. Si devuelve `accion: esperar_o_resolver_directamente`, secuencia, cambia de proveedor, espera al reset o resuélvelo tú; no lances igualmente. Antes de lanzar, aplica la confirmación por lanzamiento y, si `requiere_autorizacion_usuario: true`, también la autorización de primera prueba.

### Confirmación por lanzamiento para Fable, Astra y Carbon

**Antes de cada lanzamiento de un subagente con Fable, Astra o Carbon, pide confirmación explícita al usuario y espera su respuesta.** Aplica la regla por familia aunque cambie la versión o el alias, tanto con herramientas nativas como por CLI y en cualquier fase, incluidos reintentos en sesiones nuevas y escalados. Una autorización registrada, una aprobación anterior o la selección de `orq` no sustituyen esta confirmación.

Usa la herramienta de preguntas del entorno (o pregunta en texto si no existe). Indica la tarea, el modelo exacto y el esfuerzo, y explica qué ventaja concreta esperas del modelo tope de gama frente al inferior en esa tarea. Si no hay evidencia suficiente, presenta esa ventaja como una estimación. Ofrece tres opciones:

- Confirmar este lanzamiento con el modelo tope de gama propuesto.
- Usar el modelo del escalón inferior correspondiente: **Fable → Opus, Astra → Sol, Carbon → Neon**. Mantén las comprobaciones normales de disponibilidad, cuota, aptitud para la tarea y autorización de primera prueba. Si no es viable, explica el motivo y ofrece otra opción compatible.
- No lanzar el subagente.

Si el modelo tope de gama requiere también autorización de primera prueba, puedes resolver ambas decisiones en la misma pregunta, conservando la opción de baneo permanente. Registra en `estado.md` la decisión y el lanzamiento concreto al que se aplica. Sin confirmación explícita no lances el modelo tope de gama ni sustituyas el modelo en silencio.

### Autorización de primera vez y baneo permanente

Cuando `orq seleccionar` devuelva `"requiere_autorizacion_usuario": true` (es decir, la versión de ese modelo aún no está registrada en el histórico de `orq`, ni autorizada ni usada antes):

1. **No lances el trabajador todavía.**
2. **Pregunta explícitamente al usuario con la herramienta de preguntas del entorno** (`AskUserQuestion` en Claude Code, `ask_question` en Antigravity o su equivalente en el harness activo; solo en texto plano si el entorno no ofrece herramienta de preguntas).
3. Indica qué modelo exacto y esfuerzo vas a probar, **para qué tarea concreta** lo vas a usar (p. ej., «voy a utilizar `antigravity/gemini-4-neon` (high) para inspeccionar cómo abordar X»), que todavía no está registrado en el histórico de `orq`, y pide autorización para empezar a probarlo (**este permiso solo se pide la primera vez**).
4. Incluye siempre estas tres opciones (toma `autorizacion_pendiente` como referencia):
   - **Autorizar y empezar a probarlo** → ejecuta `orq modelo autorizar --proveedor <p> --modelo <m> [--motivo "..."]` y lanza la tarea si ya cumple la confirmación por lanzamiento, cuando aplique. Queda registrado en el histórico y no se vuelve a pedir autorización de primera prueba para esa versión.
   - **Banear este modelo permanentemente** → ejecuta `orq modelo banear --proveedor <p> --modelo <m> [--motivo "..."]` y vuelve a ejecutar `orq seleccionar` (con `--sin-sandbox-autorizado` si el rol escribe). Un modelo baneado queda bloqueado en el histórico para siempre: no vuelve a seleccionarse, proponerse ni lanzarse para absolutamente nada (`orq seleccionar` lo excluye y `orq comando`/`lanzar` lo rechazan).
   - **No usarlo en esta tarea (solo esta vez)** → vuelve a ejecutar `orq seleccionar ... --excluir <proveedor>/<modelo>`, con `--sin-sandbox-autorizado` si el rol escribe, para elegir otra alternativa sin banearlo.

Solo se levanta un baneo si el usuario lo solicita explícitamente (`orq modelo desbanear --proveedor <p> --modelo <m>`).

Para evitar preguntas repetidas al empezar con histórico vacío, ejecuta `orq modelo pendientes --capacidad <capacidad.json>` al inicio de la ejecución y agrupa la autorización o el baneo de los candidatos pendientes. Para Fable, Astra y Carbon, plantea la primera prueba al confirmar un lanzamiento concreto, no en esa consulta inicial.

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
| Reserva / agotado / rechazado | No lanzar sobre ese presupuesto; transferir trabajo viable o guardar punto de reanudación con el reset |
| Desconocido u obsoleto | Refrescar o pedir lectura del panel; no tratarlo como libre ni como agotado; tandas de uno |

Antes de esperar a un reset, busca otra vía con un presupuesto con margen. Elige un modelo equivalente o divide la tarea. Esperar horas es el último recurso.

Evalúa siempre el mínimo restante entre todas las ventanas aplicables al modelo candidato, globales y específicas. No sumes porcentajes de ventanas ni de proveedores; varios modelos pueden compartir un presupuesto, así que cambiar a un modelo inferior no crea cuota. No inventes equivalencias tokens→porcentaje→dinero.

### Bucle de supervisión

Consulta cuota al inicio, antes de cada tanda y de integración/revisión, al terminar una tanda significativa, y ante avisos, errores de límite o resets. Antes de cada lanzamiento comprueba la última lectura y los trabajos en vuelo; reutiliza una lectura reciente en la misma tanda. Si una ejecución larga supera cinco minutos sin telemetría nueva, intenta refrescar respetando la caché y los límites del proveedor. No hagas polling continuo.

Arranca con hasta dos trabajadores simultáneos por proveedor (`concurrencia_max`), si las dependencias y la cuota lo permiten. Amplía solo con datos suficientes; con presión o incertidumbre, reduce a uno sobre el presupuesto afectado. Reservar un porcentaje es planificación, no una garantía: otras sesiones y dispositivos también consumen.

## 3. Fase 0: contratos antes de paralelizar

Con el informe de exploración, define interfaces, nombres, datos, rutas, módulos de cliente y registros compartidos. Instala dependencias necesarias antes de abrir escritores paralelos, directamente o mediante un único trabajador de preparación.

Puedes escribir contratos pequeños; delega a un único trabajador si son extensos. Comprueba su coherencia y congela una versión del contrato que todos los briefs referencien. Asigna propietario a cada archivo compartido, incluido manifiesto y lockfile.

Divide por entregables independientes, no por número deseado de agentes, y evita microdelegaciones cuyo coste de coordinación supere su beneficio. Si dos tareas necesitan escribir el mismo archivo, serialízalas o asigna la parte común a la fase de integración. Un cambio posterior de contrato exige detener las pistas afectadas y actualizar sus briefs antes de continuar.

## 4. Fase 1: pistas paralelas

Usa [plantillas/brief.md](plantillas/brief.md): bloque común más bloque de pista. Los CLI lo reciben por stdin; los subagentes nativos, en su encargo. Antes de cada tanda, vuelca la tabla de tareas a un `plan.json` (`{"tareas": [{"id", "fase": exploracion|pistas|integracion|revision, "estado": pendiente|lanzado|en_curso|terminado|fallido|timeout|cancelado, "archivos": [...], "solo_lectura", "modelo": "proveedor/modelo", "sesion", "reasignada_desde"}]}`) y ejecuta `orq validar-plan <scratch>/plan.json`: comprueba propiedad exclusiva, ausencia de comodines, integración serial, revisión de solo lectura y relevos.

Una vez confirmada la elección del modelo cuando corresponda según la sección 2, lanza con la herramienta nativa (`orq comando --sin-sandbox-autorizado` devuelve sus parámetros) o con el supervisor `orq lanzar --sin-sandbox-autorizado`, que envía el brief en UTF-8, fija deadline, registra PID y código de salida y termina solo su propio árbol. Registra cada lanzamiento con `orq registrar asignacion` y pasa `--asignacion <id>` a `orq lanzar --sin-sandbox-autorizado` para guardar su PID y cerrarla automáticamente al terminar (la evaluación de calidad sigue aparte). Con la herramienta nativa, empieza siempre la `description` por el ID de la tarea del plan entre corchetes, seguido de un espacio: `[P1-desktop-sesiones] Implementa la sesión`.

Si la sesión corre dentro de Orquestador Desktop, la aplicación muestra en vivo y en solo lectura el árbol de subagentes (nativos y lanzados con `orq lanzar`) con su transcripción. La fase y los archivos de cada pista salen del último `plan.json` validado sin errores, y la tarea y el motivo de selección, de `--asignacion`. En los subagentes nativos, el rol, la fase y los archivos salen del ID entre corchetes de la `description`. Sin esos datos, el trabajador aparece sin ellos. Fuera de la aplicación el flujo es el mismo.

Reglas de todos los trabajadores:

- Escribir exclusivamente los archivos enumerados como propios, incluidos nuevos archivos, pruebas y su informe. Leer otros archivos está permitido. No reclamar directorios solapados mediante comodines amplios.
- Proponer cambios a archivos ajenos en el informe; no aplicarlos. No revertir trabajo de otro agente.
- Durante las pistas paralelas: nada de comandos Git, instalaciones de dependencias, builds globales ni format de todo el proyecto. Prettier solo sobre archivos propios. Pruebas focalizadas solo si el brief las autoriza y no alteran recursos compartidos.
- Un puerto y un perfil de navegador por trabajador. No compartir bases de datos de pruebas, salidas generadas o cachés escribibles si pueden provocar carreras.
- No crear otros agentes ni sesiones por su cuenta: todo lanzamiento pasa por el orquestador, que controla cuota y propiedad.
- No escribir en el histórico compartido ni autoevaluarse: su informe es evidencia, no puntuación.
- Entregar únicamente lo pedido. No añadir páginas, abstracciones, dependencias o funcionalidades «de regalo».
- Terminar con informe de archivos tocados, resultado, verificaciones y sus salidas, no verificado, propuestas ajenas, bloqueos, evidencias y procesos limpiados.

Supervisa estado y progreso sin repetir el trabajo. No confundas un proceso arrancado con un agente terminado, ni un informe escrito con salida correcta. Registra ID/PID, salida final y código de retorno. Si un trabajador falla o queda limitado, recoge su estado parcial, confirma que terminó y luego reasigna los archivos: nunca dos escritores sobre el mismo alcance.

### Corrección y escalado

Clasifica cada resultado insatisfactorio antes de actuar (tabla en [referencias/seleccion.md](referencias/seleccion.md)): infraestructura, permisos, cuota, comprensión, implementación, integración o capacidad. Cierra la asignación con esa causa y pide la siguiente decisión con `orq seleccionar ... --fallo <proveedor>/<modelo>:<causa>` (con `--sin-sandbox-autorizado` si el rol escribe):

- Infraestructura o permisos: corrige el entorno por medios autorizados y reintenta; no penaliza al modelo.
- Cuota: cambia de presupuesto o espera el reset; no penaliza.
- Comprensión o implementación: una corrección acotada al mismo trabajador con contexto adicional; si vuelve a fallar, escalado.
- Capacidad: escalado a un modelo de gama no inferior o con calidad demostrada superior, también de otro proveedor; puede convenir una revisión independiente previa.
- Integración: revisa contratos y briefs antes de reasignar.
- Límite de intentos (`max_intentos_tarea`): detente y comunica el bloqueo, o resuélvelo directamente si es pequeño.

Antes de reasignar archivos, confirma que el escritor anterior ha terminado.

## 5. Fase 2: integración serial

Cuando todos los escritores hayan terminado, transfiere explícitamente la propiedad a un único integrador seleccionado con `rol: integracion`. Dale los contratos, informes y propuestas pendientes.

El integrador conecta las piezas, corrige incompatibilidades, elimina duplicación, retira previews temporales y ejecuta los comandos reales de **format, test, build y audit** que correspondan al proyecto. Aquí cesan las restricciones propias de la fase paralela; cualquier dependencia nueva debe seguir dentro del alcance decidido. Distingue fallos nuevos, problemas preexistentes y comprobaciones que no pudieron ejecutarse. No ocultes errores ni inventes comandos que no existen en ese stack.

## 6. Revisión independiente y visual

Selecciona el revisor con `rol: revision` y `--autores` con los modelos que implementaron e integraron: se prefiere otro modelo, a ser posible de otro proveedor, y solo lectura forzada (`codex exec -s read-only`, el perfil revisor de Kimi o los ajustes de revisor de Antigravity). En revisión y exploración `orq lanzar --sin-sandbox-autorizado` aplica solo lectura. Kimi y Antigravity no tienen shell en ese modo, así que déjales el diff en un archivo del scratchpad. Lanza una sesión nueva con el alcance original, criterios, estado inicial y diff integrado. Pide hallazgos concretos con archivo/línea, impacto y propuesta; nada de editar. Consulta [referencias/cli.md](referencias/cli.md) en lugar de asumir que `codex review --uncommitted` acepta instrucciones personalizadas en cualquier versión. Un mismo agente nunca valida exclusivamente su propio trabajo.

Para interfaz visual, pide a un trabajador capturas reproducibles con Chrome headless, viewport definido y ubicación en el scratchpad. Compáralas tú con la referencia: la fidelidad visual es el criterio principal de aceptación visual, junto con funcionamiento y ausencia de errores. No sustituyas mirar las capturas por leer «se ve bien» en un informe. Si no hay interfaz, no inventes esta fase.

Cada captura tiene un límite de **60 segundos** (`timeout` en Unix o deadline real en Windows) y limpieza del árbol de procesos propio al acabar, también si falla. Cierra navegadores y dev servers lanzados para la tarea; no mates los del usuario. Un Chrome huérfano puede mantener abierto un `codex exec` que ya produjo su informe.

## 7. Cierre

Revisa el diff contra el alcance y el estado inicial, recorta añadidos no solicitados de esta ejecución y resuelve hallazgos. Delega correcciones grandes, aplica directamente solo ajustes pequeños. Repite las comprobaciones afectadas por los cambios finales y exige nueva revisión si cambia una pieza sustancial.

Actualiza el histórico **cuando conozcas los resultados relevantes**, no cuando un trabajador declare haber terminado ([referencias/historico.md](referencias/historico.md)): `orq registrar cierre` con estado, causa, duración y métricas observadas, y `orq registrar evaluacion` por fuente (`objetiva` para pruebas/build, `revision` para hallazgos verificados, `orquestador` para tu valoración). Las correcciones o el feedback posterior del usuario se registran con `fuente: usuario`, que prevalece sobre una valoración positiva tuya.

Confirma que no quedan escritores, previews temporales ni procesos propios abiertos. Conserva informes y evidencias útiles en el scratchpad, cierra la ejecución en el histórico (`orq registrar fin-ejecucion`) y actualiza el punto de reanudación. No hagas commit/push salvo petición del usuario.

Entrega un resumen breve con:

- Qué quedó terminado y qué falta.
- Verificaciones realizadas, fallos y evidencias visuales cuando proceda.
- Una sección **Árbol de subagentes**, con el orquestador como raíz y una rama por cada sesión realmente lanzada. Para cada subagente indica el rol, proveedor/modelo exacto, esfuerzo, acción concreta que realizó y resultado. Distingue los intentos fallidos y los relevos; si no se llegó a ejecutar la acción, indícalo. No incluyas candidatos ni tareas solo planificadas. Si no hubo lanzamientos, indica «No se lanzaron subagentes».
- Una línea de motivo por cada selección relevante, exploración y escalado.
- Última cuota observada con su hora, o limitación de visibilidad; nunca un saldo ni una métrica inventados.

Ejemplo de **Árbol de subagentes**:

```text
Orquestador
├── Exploración — codex/gpt-6.1-sol (high): localizó las rutas afectadas.
└── Revisión — claude/claude-opus-5-5 (high): revisó el diff y detectó una prueba faltante.
```

Si todos los presupuestos útiles están al límite, cierra con estado reanudable y resets conocidos. Completar menos trabajo con un bloqueo explícito es mejor que agotar al orquestador y perder la coordinación.

## Consulta e inspección

`orq stats [--proveedor p] [--modelo m] [--categoria c]` muestra perfiles con muestras, peso efectivo, media, cota inferior, fiabilidad y fallos operativos. `orq historial` lista asignaciones recientes con evaluaciones y motivo de selección (y avisa si alguna sigue `lanzado` con proceso inexistente). `orq modelo listar|pendientes|autorizar|banear|desbanear` inspecciona y gestiona autorizaciones de primera prueba y baneos permanentes en el histórico. `orq proveedor activar|desactivar <id>` enciende o apaga un proveedor cuando el usuario lo pida (detalle y altas de proveedores y modelos: [referencias/proveedores.md](referencias/proveedores.md)).
