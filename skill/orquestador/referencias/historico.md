# Histórico de rendimiento

Implementación: comandos `orq registrar`, `seleccionar`, `stats`, `historial`, `metricas`, `progreso` y `modelo`.

## Almacenamiento

SQLite embebido en `orq`, en modo WAL con `busy_timeout` y transacciones `IMMEDIATE`. Se eligió frente a JSONL porque varias sesiones (Claude, Codex, Kimi, Antigravity) pueden cerrar tareas a la vez, las estadísticas necesitan agregaciones y filtros, y el esquema se versiona con `PRAGMA user_version`. JSONL obligaría a bloqueos propios en Windows, a leer todo el archivo en cada consulta y a migraciones manuales.

Ubicación: `historico.sqlite3` en la carpeta de datos de Orquestador Desktop, compartida por todos los orquestadores y fuera de repositorios y scratchpads:

- Windows: `%LOCALAPPDATA%\OrquestadorDesktop\historico.sqlite3`
- Otros sistemas: el directorio local de datos de la plataforma más `OrquestadorDesktop`.
- Alternativa: variable `ORQ_DATA_DIR` (toda la carpeta de datos) o `--db` (solo para ese comando).

El histórico queda fuera del alcance asignado a cada trabajador. El orquestador y el supervisor gestionan sus escrituras. Un código más antiguo que el esquema del archivo se niega a abrirlo.

## Contenido

| Tabla | Datos |
| --- | --- |
| `ejecuciones` | ID, fecha, proveedor/modelo/versión del orquestador, ruta del scratchpad, estado, modo (`normal` \| `noche`) |
| `tareas` | Rol, categorías, subcategoría, complejidad, criticidad, descripción ≤ 200 caracteres |
| `selecciones` | Elegido, acción, exploración, confianza, motivo y resumen de candidatos |
| `asignaciones` | Intento, proveedor, modelo, versión, familia, esfuerzo, adaptador, exploración, escalado desde, inicio/fin/duración, estado, causa de fallo, código de salida, PID, métricas, evidencias, autorización registrada que la cubrió |
| `evaluaciones` | Fuente, evaluador, confianza, resultado, calidad, cumplimiento de requisitos e instrucciones, pruebas superadas/fallidas, iteraciones, correcciones, intervenciones humanas, notas ≤ 500, evidencias |
| `autorizaciones_modelos` | Proveedor, modelo, versión (o `''` para baneo global de todas las versiones), estado (`autorizado` \| `baneado`), fecha y motivo |
| `autorizaciones_ejecucion` | Ejecución, familia, tareas (o toda la ejecución), máximo de lanzamientos y fecha |

El esquema va por la versión 5, que añadió `autorizaciones_ejecucion` y `autorizacion_id` en `asignaciones`; la 4 añadió `modo` a `ejecuciones`. Un histórico v4 de solo lectura se consulta sin migrar, sin autorizaciones; uno anterior de solo lectura necesita su migración y falla. Un `orq` anterior a la versión 5 se niega a abrir un histórico migrado.

Las intervenciones humanas son veces que el usuario tuvo que desbloquear, corregir o rehacer algo del trabajador. Las evidencias son referencias (nombres o rutas del scratchpad: informes, logs, capturas), no su contenido.

Prohibido guardar: prompts o briefs completos, diffs, contenido del código, credenciales, tokens, datos personales innecesarios. Las escrituras rechazan textos largos y patrones típicos de secretos.

## Cuándo y cómo registrar

Todo lo escribe el orquestador con `orq registrar <tipo> --datos <archivo.json | - | JSON en línea>`:

1. Registra la `ejecucion` al preparar. `seleccionar --registrar` y `seleccionar --asignar` registran la tarea y la selección.
2. Usa `seleccionar --asignar` justo antes de lanzar. Si la acción es `delegar` y hace falta confirmación o autorización, resuélvela y usa `registrar asignacion` con el `seleccion_id`. En ambos casos la asignación queda `lanzado`, con el siguiente intento de la tarea, y cuenta como trabajo en vuelo. Si eliges otro modelo, registra la elección con `seleccionar --forzar ... --motivo` ([seleccion.md](seleccion.md#elección-del-orquestador)). Al pasar `--asignacion <id>` a `orq lanzar`, el supervisor guarda su `pid` y actualiza el cierre automáticamente al terminar (estado, `codigo_salida`, `duracion_s`, `causa_fallo` si es inequívoca —incluida `infraestructura` en cancelación o terminación externa— y `aviso`, `reset_cuota` y `tokens` dentro de `metricas` si los hay). Si `lanzar` falla antes de arrancar al trabajador, la cierra como `fallido`/`infraestructura`.
3. `cierre` cuando el proceso terminó y conoces el estado real (o para añadir métricas/evidencias tras el cierre automático de `lanzar`). Registra en `metricas.cuota` el delta observado leyendo `orq cuota` antes y después: es lo que permite a `seleccionar` avisar cuando el consumo típico supera lo que queda. Los campos que omites conservan su valor; un `null` explícito borra uno opcional; un `metricas` explícito sustituye el objeto entero, así que conserva `aviso`, `reset_cuota` y `tokens` si ya estaban. Con el plugin `orquestador`, los subagentes Claude nativos con `[ID]` en la `description` se cierran solos (cierre por `tarea_id` y `proveedor`, con `causa_fallo: infraestructura` si no acabaron `completed`). En ese cierre por tarea, `orq` limita `duracion_s` al tiempo transcurrido entre el `inicio` de la asignación cerrada y ahora (mínimo 0, redondeado a un decimal; solo reduce, nunca aumenta), de modo que un subagente reanudado tras registrar una asignación nueva no incluye el tiempo en pausa; el cierre por `asignacion_id` no aplica ese tope. Un corte por pausa se cierra siempre por `asignacion_id` con `estado: "cancelado"`, `causa_fallo: "infraestructura"` y `aviso: "pausa"` (también sobre una asignación ya cerrada), sin evaluación ([pausa.md](pausa.md)).
4. `evaluacion` cuando haya resultados que la sustenten: pruebas e integración (`objetiva`), hallazgos verificados de la revisión (`revision`, con `evaluador` distinto del autor), tu valoración (`orquestador`) y feedback o correcciones del usuario (`usuario`, también en sesiones posteriores).
5. `fin-ejecucion` al cerrar.

Campos por tipo (`orq registrar --help` muestra lo mismo). Las claves desconocidas se ignoran sin aviso, así que comprueba la ortografía.

| Tipo | Obligatorios | Opcionales y valores | Respuesta |
| --- | --- | --- | --- |
| `ejecucion` | `id`, `orquestador_proveedor`, `orquestador_modelo` | `orquestador_version`, `fecha` (ahora por defecto), `scratchpad` (≤ 300), `modo` (`normal` por defecto \| `noche`; si la ejecución ya existe con otro modo, código 2), `autorizaciones` ([autorizaciones registradas](#autorizaciones-registradas)) | `{ejecucion_id}` |
| `tarea` | `ejecucion_id`, `id`, `rol`, `categorias` (lista no vacía de la taxonomía), `complejidad` (1–5), `criticidad` (`baja`\|`media`\|`alta`\|`critica`) | `subcategoria` (de una de sus categorías), `descripcion` (≤ 200) | `{ok}` |
| `asignacion` | `ejecucion_id`, `tarea_id`, `proveedor`, `modelo`, `adaptador` (`claude-agent`, `claude-cli`, `codex-cli`, `kimi-cli`, `antigravity-cli`) | `version_modelo` y `familia` (de la configuración si faltan), `esfuerzo`, `exploracion` (booleano), `escalado_desde`, `seleccion_id`, `inicio`, `pid`; `autorizacion_id` lo calcula `orq` e ignora el recibido | `{asignacion_id}` |
| `cierre` | `asignacion_id`, o bien `tarea_id` + `proveedor` (la única asignación `lanzado` de esa tarea y proveedor); `estado` (`terminado`\|`fallido`\|`timeout`\|`cancelado`) | `causa_fallo` (una de `escalado.causas`), `codigo_salida`, `duracion_s`, `fin`, `metricas` (objeto; `cuota: [{presupuesto, delta_pct, observado}]`), `evidencias` (≤ 20 textos de ≤ 300), `aviso` y `reset_cuota` (texto ≤ 300; se fusionan en `metricas`), `tokens` (enteros no negativos `entrada`, `salida`, `pensamiento`, `cache_leida`, `total`; se fusionan en `metricas`) | `{ok}` |
| `evaluacion` | `asignacion_id`, `fuente` (`objetiva`\|`revision`\|`orquestador`\|`usuario`), `resultado` (`exito`\|`parcial`\|`fallo`), `confianza` (0–1) | `evaluador` (distinto del autor en `revision`), `fecha`, `calidad`, `cumplimiento_requisitos`, `cumplimiento_instrucciones` (0–1), `pruebas_ok`, `pruebas_fallidas`, `iteraciones` (1), `correcciones` (0), `intervenciones_humanas` (0), `notas` (≤ 500), `evidencias` | `{evaluacion_id}` |
| `fin-ejecucion` | `id` | `estado` (`cerrada` por defecto) | `{ok}` |

No se evalúa una asignación aún `lanzado`. Una revisión cuyo `evaluador` es el mismo modelo que implementó se rechaza como independiente. Una evaluación de calidad debe basarse en el resultado integrado y verificado, no en el informe del trabajador.

## Autorizaciones registradas

`autorizaciones` en `registrar ejecucion` recoge la confirmación previa del usuario para lanzar Fable, Astra o Carbon en esa ejecución (líneas `Autorizado:` del encargo, o una autorización dada por chat y confirmada una vez con la herramienta de preguntas). Es un registro explícito y auditable, no una prueba de que el usuario esté presente.

```json
"autorizaciones": [{"familia": "gpt-astra", "tareas": ["C1-arquitectura", "S1-seguridad"], "max_lanzamientos": 2}, {"familia": "claude-fable"}]
```

- `familia`: obligatoria; una familia con confirmación por lanzamiento de la política activa o de la instalada. Como mucho una autorización por familia.
- `tareas`: opcional, lista no vacía de ID de tarea sin repetir; sin ella cubre toda la ejecución.
- `max_lanzamientos`: opcional, entero ≥ 1; sin él no hay límite.
- Otra clave, tipo o valor sale con código 2 sin escribir nada.
- No cambian nunca: sin `autorizaciones` se conservan las registradas, las mismas (en cualquier orden) no cambian nada y otras, incluidas `[]` frente a unas registradas o unas nuevas en una ejecución que no tenía, salen con código 2: `la ejecución <id> ya existe con otras autorizaciones`.

Una autorización cubre un lanzamiento si la familia coincide, la tarea está en `tareas` (o no hay lista) y hay menos asignaciones con su `id` que `max_lanzamientos`. `registrar asignacion` guarda en `autorizacion_id` la que lo cubre y la cuenta como lanzamiento, en la misma transacción; en modo noche rechaza la familia sin cobertura o con el límite agotado (`la autorización <id> de <familia> ya agotó sus <n> lanzamientos`). No sustituye a `orq modelo autorizar` para un modelo sin probar.

`orq historial` muestra `autorizacion_id` en las asignaciones lanzadas al amparo de una autorización; con `--ejecucion <id>` lista también las autorizaciones de esa ejecución y sus lanzamientos. `orq metricas` añade `autorizaciones` a cada ejecución que tiene alguna y `lanzamientos_autorizados` al total.

## Reanudación

Para pausas y reanudaciones pedidas por el usuario en el chat, sigue [pausa.md](pausa.md).

Tras una interrupción no pedida, `estado.md` y `capacidad.json` del scratchpad indican qué estaba en vuelo; `orq historial` y `orq seleccionar` muestran avisos si hay asignaciones aún `lanzado` cuyo PID ya no existe. Confirma que esos procesos terminaron (o termínalos con `orq cancelar --meta`), ciérralas con su estado real y causa (`infraestructura` si fue la interrupción) y relanza: el nuevo intento lleva el siguiente número y no duplica muestras.

## Inspección

```
orq stats [--proveedor codex] [--modelo gpt-6.2-sol] [--categoria refactorizacion] [--json]
orq historial --ultimos 30 [--ejecucion ID] [--json]
orq metricas [--desde FECHA] [--hasta FECHA] [--ejecucion ID] [--json]
orq modelo listar|pendientes [--capacidad <capacidad.json>] [--json]
orq modelo autorizar|banear|desbanear --proveedor <p> --modelo <m> [--motivo "..."]
```

La consulta de `orq metricas` no crea, migra ni escribe el histórico: lee una copia temporal. Antes, como cualquier comando que usa la carpeta de datos por defecto, solo puede completar una sustitución pendiente. Cruza tareas y asignaciones por `(ejecucion_id, id)` y normaliza los roles antiguos (`implementador`, `integrador`, `revisor`). Las fechas son días UTC inclusivos (`AAAA-MM-DD`).

Para consultas ad hoc, el archivo se abre con cualquier cliente SQLite en solo lectura.
