# Selección, exploración y escalado

Implementación: `orq seleccionar`. Umbrales: `politica.json` de la carpeta de datos. Todo es determinista dado el histórico, la tarea y `capacidad.json`.

## Descripción de la tarea

```json
{"id": "P2", "rol": "implementacion", "categorias": ["refactorizacion", "backend"],
 "subcategoria": null, "complejidad": 3, "criticidad": "media", "verificable": true, "reversible": true}
```

- `rol`: `exploracion`, `implementacion`, `integracion` o `revision`.
- `categorias`: una o varias de la taxonomía de `politica.json` (arquitectura, implementación, debugging, refactorización, testing, seguridad, rendimiento, integración de APIs, bases de datos, investigación, documentación, DevOps, revisión). Se amplía editando ese archivo.
- `complejidad` 1-5: 1 búsqueda o cambio mecánico; 3 cambio con varias piezas; 5 diseño o depuración difícil con alto acoplamiento.
- `criticidad`: impacto si sale mal. `alta`/`critica` para autenticación, datos, seguridad, migraciones, integraciones complejas o revisión final de piezas delicadas.
- `verificable` y `reversible` habilitan la exploración.
- Atributos opcionales de requisitos/duración:
  - `requiere_build` (`bool`): exige `escritura_comandos` en el adaptador (igual que `rol: integracion`).
  - `requiere_escritura_comandos` (`bool`): exige `escritura_comandos` en el adaptador (p. ej. scripts que escriben evidencias).
  - `requiere_red` (`bool`): exige `red: true` en el adaptador (excluye sandboxes sin red como Codex `workspace-write` o Antigravity).
  - La opción `sin_sandbox_autorizado` (`bool`, o `orq seleccionar --sin-sandbox-autorizado`) evita exclusiones por las restricciones del sandbox predeterminado. Cuando ese modo resuelve una restricción de la tarea, el candidato sale con `sin_sandbox: true`. Cuándo pasa la skill la bandera: [cli.md](cli.md#adaptadores-y-supervisor).
  - `duracion` (`corta` | `media` | `larga`): interactúa con presupuestos `perfil: "breve"` (`corta` permite incluso tareas complejas/difíciles en presupuesto breve; `larga` las excluye).

## Puntuación de una muestra

Cada asignación evaluada produce una puntuación 0-1 con la evaluación de **mayor autoridad**: `usuario` > `objetiva` (pruebas, build, audit, comparación de capturas) > `revision` (hallazgos de un revisor independiente) > `orquestador`. La autoevaluación del trabajador no se registra. La puntuación combina resultado (éxito 1, parcial 0,5, fallo 0), calidad, cumplimiento de requisitos e instrucciones y proporción de pruebas superadas, y resta correcciones e intervenciones humanas. Un fallo queda limitado a 0,2.

Si las fuentes se contradicen (una dice éxito y otra fallo, o el usuario discrepa), gana la de mayor autoridad y la muestra pesa la mitad (`factor_contradiccion`).

Los reintentos de una misma tarea con el mismo modelo forman **una sola muestra**: cuenta el último resultado evaluado menos 0,1 por intento adicional. Los fallos de infraestructura, permisos, cuota o integración (`penaliza: false`) no entran en la calidad; se cuentan aparte como `fallos_operativos`. Los cortes por pausa (`estado: "cancelado"` con `metricas.aviso == "pausa"`) no cuentan como intento adicional, no descuentan 0,1 y tampoco entran en la evidencia ni en `fallos_operativos`; cualquier otro `cancelado` se trata como hasta ahora.

## Perfil por modelo

Beta(1,1) actualizada con puntuaciones fraccionarias. Peso de cada muestra = solape de categorías × peso de la fuente × confianza × recencia (semivida `semivida_dias`) × contradicción.

Complejidad: un éxito en una tarea más simple que la pedida pesa `descuento_complejidad`^diferencia; un fallo en una más difícil, también. Diez tareas triviales no equivalen a diez complejas.

Se informa: tareas, peso efectivo `n_eff`, media, cota inferior unilateral al 95 % (`lcb`), fiabilidad (cumplimiento de instrucciones), duración mediana y consumo de cuota observado por presupuesto.

**Versiones:** las estadísticas se separan por `(proveedor, modelo, versión)`. Los datos de otras versiones de la misma `familia` aparecen solo como «referencia provisional» en el motivo y nunca cuentan como evidencia de la versión nueva.

## Etapas

1. **Filtros duros.** Modelo no baneado por el usuario en `historico.sqlite3` (`autorizaciones_modelos`); no descartado con `--excluir` (repetible o separado por comas) para esta tarea; no prohibido por `modelos_prohibidos` (decisión del usuario: nunca highspeed ni versiones antiguas); proveedor y modelo habilitados; adaptador verificado; integración usable desde el orquestador (`solo_desde`); rol admitido; escritura para implementar o integrar; `escritura_comandos` si es `integracion`, `requiere_build` o `requiere_escritura_comandos`; `red` si `requiere_red`; solo lectura `forzada` o `parcial` para revisar o explorar; esfuerzo resoluble sin rebaja; modelo no marcado `no_disponible`; cuota no agotada ni en reserva, salvo la [reserva liberada antes del reset](cuotas.md#reservas-configurables); perfil de presupuesto (`perfil: "breve"` solo acepta tareas `duracion: "corta"`, `revision`/`exploracion` o `implementacion` de complejidad ≤ 2, nunca `duracion: "larga"` ni pistas largas); concurrencia de presupuesto (`max_en_vuelo`, 1 para `breve`) y de proveedor libre. Con cuota en presión o desconocida, una sola tarea en vuelo en ese proveedor. En una ejecución en [modo noche](#modo-noche), además, la barrera de ese modo.
2. **Clases de calidad** con `min_muestras` y `calidad_minima` de la criticidad:
   - 0, *demostrada*: `n_eff ≥ min_muestras` y `lcb ≥ calidad_minima`.
   - 2, *demostrada insuficiente*: `n_eff ≥ min_muestras` y media < `calidad_minima`. Se excluye aunque tenga mucha cuota.
   - 1, *sin evidencia suficiente o no concluyente*: solo es elegible si su gama alcanza `gama_minima_sin_evidencia` de la criticidad (premium salvo en criticidad baja).
3. **Referencia y equivalencia.** Si hay clase 0, la referencia es la de mayor `lcb` y son equivalentes las de clase 0 cuya media y `lcb` quedan dentro de `margen_equivalencia` (0 en críticas: solo empates). Sin clase 0, la referencia es la clase 1 de mayor gama (y después hipótesis favorables) y son equivalentes las de la misma gama: equivale a la política anterior de usar modelos equivalentes al orquestador.
4. **Desempate entre equivalentes**, con un orden total que no depende del número de candidatos ni del orden de `proveedores.json`: independencia respecto a `--autores` (en revisión, preferir otro modelo y otro proveedor); estado de cuota (`normal` > `presión` > `desconocido`); garantía de solo lectura en revisión; fiabilidad, primero las que quedan dentro de `margen_equivalencia` de la mejor fiabilidad conocida entre los equivalentes, después las desconocidas y al final las menores; etiqueta de confianza; consumo mediano en el presupuesto de menor id observado en al menos dos equivalentes; gama más eficiente (estimación, no medida); mayor holgura sobre la reserva; menor duración mediana; por último, id de proveedor e id de modelo. Un consumo, una holgura o una duración desconocidos van detrás de los conocidos.

Una lectura de cuota abundante no puede rescatar a un modelo excluido en las etapas 1-2 ni a uno no equivalente en la 3.

Las categorías y la subcategoría se comprueban contra la taxonomía de `politica.json` con o sin `--registrar`: una categoría desconocida sale con código 2. El motivo de la clase 1 muestra la magnitud que decide, el peso efectivo frente al mínimo: `sin evidencia suficiente (peso efectivo 3.2 < mínimo 5 para criticidad media; 28 tareas)`, o `evidencia no concluyente (cota inferior … < calidad mínima …)` cuando el peso basta pero la cota inferior no.

### Elección del orquestador

Usa `orq seleccionar ... --ejecucion <id> --asignar` justo antes de lanzar. Si devuelve un `asignacion_id`, úsalo para el lanzamiento. Si la acción es `delegar` y queda pendiente una confirmación o autorización, resuélvela antes de usar `registrar asignacion` con el `seleccion_id` de la decisión.

Si eliges otro modelo por la presión de cuota o por petición del usuario, ejecuta `orq seleccionar ... --ejecucion <id> --forzar <proveedor>/<modelo> --motivo "<por qué>" --asignar`. Para registrar solo la decisión usa `--registrar`. Los filtros duros se mantienen. Un modelo baneado, prohibido, deshabilitado o sin la escritura que el rol exige sale con código 2. La evidencia, la reserva y la concurrencia se ignoran y figuran en `limitaciones` si habrían descartado el modelo. El motivo debe ser una sola línea sin secretos. Si no cumple ese formato, `orq` sale con código 2 sin registrar nada. El motivo registrado conserva la elección que habría hecho `orq`.

### Primera prueba de un modelo y baneos

Si el candidato elegido no aparece aún en `historico.sqlite3` (ni en `autorizaciones_modelos` como `autorizado` ni en `asignaciones` para esa `(proveedor, modelo, versión)`), `seleccionar` devuelve `requiere_autorizacion_usuario: true` y `autorizacion_pendiente` con la pregunta sugerida y tres opciones (`autorizar`, `banear`, `rechazar_esta_vez`). El orquestador debe consultar al usuario con `AskUserQuestion`/`ask_question` (o equivalente) **antes de lanzar**:

- `autorizar` → `orq modelo autorizar --proveedor <p> --modelo <m>` registra la versión y evita volver a pedir la autorización de primera prueba en usos posteriores.
- `banear` → `orq modelo banear --proveedor <p> --modelo <m>` bloquea el modelo permanentemente en todas sus versiones (etapa 1, `orq comando`, `orq lanzar` y `registrar asignacion`).
- `rechazar_esta_vez` → re-ejecuta `orq seleccionar --excluir <proveedor>/<modelo>` (con `--sin-sandbox-autorizado` si el rol escribe) sin banearlo.

Para autorizar en lote al principio de una ejecución con histórico vacío, `orq modelo pendientes --capacidad <capacidad.json> [--criticidad baja|media|alta|critica]` devuelve todos los candidatos plausibles aún sin autorizar ni banear.

Las familias de `familias_confirmacion_lanzamiento` en `politica.json` quedan fuera de esa consulta al usuario en lote. Si falta el campo, se aplican los valores por defecto `claude-fable`, `gpt-astra`, `gemini-carbon`. Cuando la `familia` del `elegido` está en la lista, `orq seleccionar` devuelve `requiere_confirmacion_lanzamiento: true` y lo indica en `explicacion`, también con `--forzar` o si el modelo ya está autorizado, salvo en dos casos: si una [autorización registrada](historico.md#autorizaciones-registradas) de la ejecución cubre esa familia y tarea, omite el campo y añade `autorizacion_id`, y en [modo noche](#modo-noche) nunca lo devuelve, porque la familia sin cobertura queda excluida. El orquestador pide [confirmación por lanzamiento](../SKILL.md#confirmación-por-lanzamiento-para-fable-astra-y-carbon) en cada uso que no cubra una autorización registrada.

### Modo noche

Con `--ejecucion <id>` de una ejecución registrada con `"modo": "noche"`, un filtro duro más, evaluado después de los demás (un candidato ya excluido conserva su motivo), deja `excluido: "modo noche: <razón>"`:

- R1: `la familia <familia> requiere confirmación del usuario en cada lanzamiento`, si la familia necesita confirmación y ninguna [autorización registrada](historico.md#autorizaciones-registradas) la cubre para esa tarea.
- R1b: `la autorización <id> de <familia> ya agotó sus <n> lanzamientos`, si la autorización de esa familia y tarea llegó a su `max_lanzamientos`.
- R2: `<proveedor>/<modelo> no está autorizado ni probado`, justo cuando hoy devolvería `requiere_autorizacion_usuario: true`, para la versión activa y, si el modelo está en `proveedores.json` de la carpeta de datos, también para la instalada. Una autorización registrada no lo levanta.
- R3: `<proveedor>/<modelo> está baneado por el usuario: <motivo>`, si el modelo instalado con ese ID o alias está baneado para todas sus versiones o para la instalada, aunque `--config` declare otra versión o un alias.
- Si se cumplen varias, R1 o R1b, después R3 y después R2.

En modo noche las familias con confirmación son las de la política activa más las de `politica.json` de la carpeta de datos (las predeterminadas si falta), y la familia del modelo es la de la configuración activa y también la de cada modelo de `proveedores.json` de la carpeta de datos con ese id o alias; basta con que una necesite confirmación. Si uno de esos dos archivos existe pero no se puede leer o validar, `orq` sale con código 2 en vez de seguir. Así, ni `--politica` ni `--config` relajan la barrera. Si las dos familias necesitan confirmación y son distintas, ninguna autorización cubre el modelo.

La salida añade `"modo": "noche"` justo después de `"tarea"`, nunca trae `requiere_autorizacion_usuario: true` ni `requiere_confirmacion_lanzamiento`, y `autorizacion_pendiente` es `null`. Si el elegido es de una familia cubierta, añade `autorizacion_id`. `--forzar` sobre un modelo que cumple una razón sale con código 2, `error: la ejecución <id> está en modo noche: <razón>`, sin registrar nada. Una `--ejecucion` inexistente se trata en modo normal (con `--registrar` ya falla, porque la ejecución debe existir). En modo normal, sin autorizaciones, la salida no cambia; con una que cubre al elegido, omite `requiere_confirmacion_lanzamiento` y añade `autorizacion_id`.

La misma barrera, con ese error y código 2 sin escribir, se aplica en `registrar asignacion`, que cubre también a los trabajadores Claude nativos, guarda el id y la versión configurados del modelo (rechaza una `version_modelo` o `familia` que los contradiga) y el `autorizacion_id` que cubre la asignación, y en `comando` y `lanzar` con `--asignacion`: el modo es el de la ejecución de la asignación, la barrera se evalúa sobre `--proveedor`/`--modelo`, que deben ser los de la asignación, R2 no cuenta la propia asignación y R1 no se aplica si la asignación ya lleva una autorización de esa familia. `lanzar` solo acepta una asignación `lanzado` que nadie lanzó aún, y `comando` solo una que siga `lanzado`: si ya se lanzó o está cerrada, sale con código 2 sin tocarla. Si `lanzar` rechaza por otro motivo, cierra la asignación como `fallido`/`infraestructura` sin arrancar nada. Sin `--asignacion` no hay ejecución asociada y rige el modo normal.

### Arranque sin histórico

Sin muestras, todos son clase 1: se elige la gama más alta disponible y se desempata por cuota. No se inventan rankings ni especialidades. `hipotesis` en un modelo (`{"documentacion": "favorable"}`) solo desempata dentro de la misma gama, y la confianza sigue siendo «baja».

### Confianza

- `baja`: clase 1 (sin evidencia suficiente).
- `media`: clase 0 con `n_eff` menor que el doble del mínimo.
- `alta`: clase 0 con `n_eff` al menos el doble del mínimo.

## Exploración controlada

Solo si está habilitada, la tarea es de una criticidad listada en `exploracion.criticidades` (por defecto baja y media), es verificable y reversible, no viene de un fallo y la fracción de exploraciones de la ejecución no supera `fraccion_max` contando esta. La exploración excluye las familias de `familias_confirmacion_lanzamiento` y elige el candidato de clase 1 con menos evidencia, cuota normal y fuera del conjunto equivalente. Si no queda ningún candidato para explorar, se devuelve el mejor equivalente. `--sin-exploracion` la desactiva; nunca es obligatoria.

Comparar dos agentes sobre la misma tarea es una decisión explícita del orquestador, no automática: solo con cuota holgada, en worktrees o copias aisladas, sin que ambos escriban los mismos archivos, y registrando cada ejecución como asignación propia. Lo integrado es la versión elegida tras revisarlas.

## Corrección y escalado

| Causa | Penaliza | Acción por defecto |
| --- | --- | --- |
| `infraestructura` (CLI caído, red, proceso colgado, Chrome huérfano) | No | Corregir entorno y reintentar el mismo modelo |
| `permisos` (herramienta denegada, sandbox) | No | Corregir el entorno o usar una integración compatible con el rol |
| `cuota` (rechazo o aviso de límite) | No | Otro presupuesto o esperar reset (`reset_cuota` en `meta.json`) |
| `integracion` (piezas incompatibles por contrato) | No | Revisar contratos y briefs |
| `comprension` (malinterpretó el encargo) | Sí | Una vez más al mismo trabajador con contexto adicional |
| `implementacion` (errores corregibles) | Sí | Una corrección acotada al mismo trabajador |
| `capacidad` (no alcanza el nivel requerido) | Sí | Escalar a gama no inferior o calidad demostrada superior, también entre proveedores |

Tras `max_reintentos_mismo_modelo` correcciones penalizables se escala. Con `max_intentos_tarea` intentos en total la acción es `detener`; los cortes por pausa (`estado: "cancelado"` con `aviso: "pausa"`) no cuentan en ese total ni en los reintentos del mismo modelo ([pausa.md](pausa.md)). Si el orquestador atribuye mal una causa (por ejemplo, el integrador falló por capacidad y no por contrato), corrige la causa en el cierre antes de evaluar.

## Coste efectivo de delegación

Solo se usa entre equivalentes. Métricas observadas: duración, delta de cuota medido en el mismo presupuesto antes y después (`observado: true`), correcciones y reintentos (ya penalizan la calidad). Cuando la mediana del delta observado de un candidato alcanza su margen sobre la reserva, `seleccionar` lo avisa en `limitaciones` (`consumo típico X % ≥ margen Y % en <presupuesto>`): no lances varias pistas en paralelo sobre ese presupuesto. El aviso solo existe si registras `metricas.cuota` al cerrar ([historico.md](historico.md#cuándo-y-cómo-registrar)). Estimaciones: gama como indicador de coste relativo dentro de un presupuesto. No se convierten porcentajes de cuota, tokens y dinero entre sí ni se comparan porcentajes de presupuestos distintos. El coste de preparar brief, supervisar, revisar e integrar justifica no delegar microtareas.
