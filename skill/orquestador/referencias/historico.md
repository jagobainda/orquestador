# Histórico de rendimiento

Implementación: comandos `orq registrar`, `seleccionar`, `stats`, `historial`, `metricas` y `modelo`.

## Almacenamiento

SQLite embebido en `orq`, en modo WAL con `busy_timeout` y transacciones `IMMEDIATE`. Se eligió frente a JSONL porque varias sesiones (Claude, Codex, Kimi, Antigravity) pueden cerrar tareas a la vez, las estadísticas necesitan agregaciones y filtros, y el esquema se versiona con `PRAGMA user_version`. JSONL obligaría a bloqueos propios en Windows, a leer todo el archivo en cada consulta y a migraciones manuales.

Ubicación: `historico.sqlite3` en la carpeta de datos de Orquestador Desktop, compartida por todos los orquestadores y fuera de repositorios y scratchpads:

- Windows: `%LOCALAPPDATA%\OrquestadorDesktop\historico.sqlite3`
- Otros sistemas: el directorio local de datos de la plataforma más `OrquestadorDesktop`.
- Alternativa: variable `ORQ_DATA_DIR` (toda la carpeta de datos) o `--db` (solo para ese comando).

El histórico de la versión anterior de la skill (`%LOCALAPPDATA%\orquestador\historico.sqlite3` o `ORQUESTADOR_HISTORICO`) solo se lee como origen de `orq migrar` ([proveedores.md](proveedores.md#carpeta-de-datos-y-primera-instalación)); `orq` nunca escribe en él.

El histórico queda fuera del alcance asignado a cada trabajador. El orquestador y el supervisor gestionan sus escrituras. Un código más antiguo que el esquema del archivo se niega a abrirlo.

## Contenido

| Tabla | Datos |
| --- | --- |
| `ejecuciones` | ID, fecha, proveedor/modelo/versión del orquestador, ruta del scratchpad, estado |
| `tareas` | Rol, categorías, subcategoría, complejidad, criticidad, descripción ≤ 200 caracteres |
| `selecciones` | Elegido, acción, exploración, confianza, motivo y resumen de candidatos |
| `asignaciones` | Intento, proveedor, modelo, versión, familia, esfuerzo, adaptador, exploración, escalado desde, inicio/fin/duración, estado, causa de fallo, código de salida, PID, métricas, evidencias |
| `evaluaciones` | Fuente, evaluador, confianza, resultado, calidad, cumplimiento de requisitos e instrucciones, pruebas superadas/fallidas, iteraciones, correcciones, intervenciones humanas, notas ≤ 500, evidencias |
| `autorizaciones_modelos` | Proveedor, modelo, versión (o `''` para baneo global de todas las versiones), estado (`autorizado` \| `baneado`), fecha y motivo |

Las intervenciones humanas son veces que el usuario tuvo que desbloquear, corregir o rehacer algo del trabajador. Las evidencias son referencias (nombres o rutas del scratchpad: informes, logs, capturas), no su contenido.

Prohibido guardar: prompts o briefs completos, diffs, contenido del código, credenciales, tokens, datos personales innecesarios. Las escrituras rechazan textos largos y patrones típicos de secretos.

## Cuándo y cómo registrar

Todo lo escribe el orquestador con `orq registrar <tipo> --datos <archivo.json | - | JSON en línea>`:

1. `ejecucion` al preparar; `tarea` y `selecciones` los crea `seleccionar --registrar`.
2. `asignacion` justo antes de lanzar (queda `lanzado`, cuenta como trabajo en vuelo). Al pasar `--asignacion <id>` a `orq lanzar`, el supervisor guarda su `pid` y actualiza el cierre automáticamente al terminar (estado, `codigo_salida`, `duracion_s` y `causa_fallo` si es inequívoca).
3. `cierre` cuando el proceso terminó y conoces el estado real (o para añadir métricas/evidencias tras el cierre automático de `lanzar`): `{"asignacion_id", "estado": terminado|fallido|timeout|cancelado, "causa_fallo", "codigo_salida", "duracion_s", "metricas": {"cuota": [{"presupuesto", "delta_pct", "observado": true|false}]}, "evidencias": [...]}`. Los campos que omites conservan su valor; un `null` explícito borra uno opcional.
4. `evaluacion` cuando haya resultados que la sustenten: pruebas e integración (`objetiva`), hallazgos verificados de la revisión (`revision`, con `evaluador` distinto del autor), tu valoración (`orquestador`) y feedback o correcciones del usuario (`usuario`, también en sesiones posteriores).
5. `fin-ejecucion` al cerrar.

No se evalúa una asignación aún `lanzado`. Una revisión cuyo `evaluador` es el mismo modelo que implementó se rechaza como independiente. Una evaluación de calidad debe basarse en el resultado integrado y verificado, no en el informe del trabajador.

## Reanudación

Tras una interrupción, `estado.md` y `capacidad.json` del scratchpad indican qué estaba en vuelo; `orq historial` y `orq seleccionar` muestran avisos si hay asignaciones aún `lanzado` cuyo PID ya no existe. Confirma que esos procesos terminaron (o termínalos con `orq cancelar --meta`), ciérralas con su estado real y causa (`infraestructura` si fue la interrupción) y relanza: el nuevo intento lleva el siguiente número y no duplica muestras.

## Inspección

```
orq stats [--proveedor codex] [--modelo gpt-6.2-sol] [--categoria refactorizacion] [--json]
orq historial --ultimos 30 [--json]
orq metricas [--desde FECHA] [--hasta FECHA] [--ejecucion ID] [--json]
orq modelo listar|pendientes [--capacidad <capacidad.json>] [--json]
orq modelo autorizar|banear|desbanear --proveedor <p> --modelo <m> [--motivo "..."]
```

La consulta de `orq metricas` no crea, migra ni escribe el histórico: lee una copia temporal. Antes, como cualquier comando que usa la carpeta de datos por defecto, solo puede completar una sustitución pendiente de `orq migrar`. Cruza tareas y asignaciones por `(ejecucion_id, id)` y normaliza los roles antiguos (`implementador`, `integrador`, `revisor`). Las fechas son días UTC inclusivos (`AAAA-MM-DD`).

Para consultas ad hoc, el archivo se abre con cualquier cliente SQLite en solo lectura.
