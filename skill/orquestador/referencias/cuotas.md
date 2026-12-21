# Consulta de cuota de suscripción

Usa mecanismos expuestos por la versión instalada. La consulta puede ser una herramienta del entorno, un comando integrado o un cliente del protocolo oficial; no extraigas credenciales ni inventes endpoints privados. Esta referencia describe integración, no incluye un monitor residente ya instalado.

`orq cuota --proveedor <id> --capacidad <scratch>/capacidad.json` ejecuta la ruta automática verificada del proveedor (Claude `/usage`, Codex app-server, API local de `kimi web`, Antigravity `agy -p /usage --output-format json`) y asigna cada medidor a los presupuestos de `proveedores.json`; los medidores sin presupuesto aparecen como aviso. Un proveedor deshabilitado no se consulta: sale con código 2 y lo dice. Para lecturas manuales: `orq cuota --presupuesto <id> --restante <pct> --fuente "<panel>" [--hora <ISO>]`. Sin `--config`, cada lectura explícita actualiza también la última cuota que muestra el panel de proveedores de Orquestador Desktop; no sustituye a `capacidad.json` de la ejecución.

Si una lectura automática no da ventanas para un presupuesto que se empareja por `limit_id` o `scope`, ese presupuesto queda con `restante_pct: null` y `ventanas: []`. El array `avisos` indica el presupuesto, el criterio de emparejamiento y que el restante es desconocido. Si el medidor aparece en la siguiente lectura, el aviso desaparece. No trates esa cuota como libre ni como agotada. Comprueba el plan de la cuenta y el catálogo, incluidos los `avisos_catalogo` de [la comprobación de capacidad](cli.md#comprobaciones-de-capacidad), y pide autorización al usuario antes de dar de alta un modelo.

## Reservas configurables

Cada presupuesto define `reserva_cierre_pct` y `umbral_presion_pct` (valores iniciales: Claude 15 y 30, Codex 10 y 30, Kimi 10 y 30, Antigravity 10 y 30). El presupuesto que consume la sesión principal aplica además `reserva_orquestador_pct` de `politica.json` (15), tomando el mayor de ambos: la reserva protege a quien coordina, sea Claude, Codex, Kimi, Antigravity u otro. Son heurísticas de la skill, no límites del proveedor. Una lectura más antigua que `cuota_caducidad_min` (30 min) cuenta como desconocida.

La cuota que queda bajo la reserva se pierde si la ventana se reinicia antes de usarla. Con `reserva_libre_antes_reset_min` en `politica.json` (120 en los valores iniciales), un presupuesto de proveedor en reserva que conserva cuota y cuyas ventanas en reserva se reinician todas dentro de ese plazo cuenta como presión: admite una sola tarea en vuelo y `limitaciones` dice `reserva liberada: reset en N min`. Necesita las ventanas con su `reset` que `orq cuota` deja en `capacidad.json`. La reserva del orquestador (`reserva_orquestador_pct`) nunca se libera. Para otra excepción, usa `--forzar` con motivo ([seleccion.md](seleccion.md#elección-del-orquestador)).

## Qué registrar

Por proveedor y medidor conserva: fuente, hora de observación, antigüedad indicada por la fuente, ámbito/modelos afectados, porcentaje **consumido**, porcentaje restante, duración y reset con zona horaria. Registra además advertencias, bloqueos y si existe uso adicional de pago.

Calcula `restante = 100 - consumido` solo con un porcentaje válido de cuota. No lo calcules a partir de tokens, dólares o tamaño de contexto. Conserva `desconocido` para datos ausentes, obsoletos o de ámbito no resuelto. Si una cuota conocida aplicable está agotada, sigue siendo un bloqueo aunque falten otros medidores.

No cambies autenticación, plan, créditos ni facturación para conseguir capacidad. Comprueba que los trabajadores usan la suscripción medida: un CLI configurado con API key podría consumir otro presupuesto. Los saldos de créditos extra no son cuota incluida.

## Claude

### Ruta principal: `/usage`

Consulta el comando integrado `/usage` desde la sesión si el entorno permite obtener su resultado sin intervención. En versiones compatibles, el Agent SDK expone `usage_report` en mensajes `assistant` al enviar ese comando. En modo no interactivo:

```sh
claude -p "/usage" --output-format stream-json --verbose
```

Comprobado con Claude Code 2.1.318 (2026-11-05) lanzado con argv directo, sin shell intermedio: el evento `assistant` trae `usage_report` en el nivel superior, con `num_turns: 0` y coste 0. Lanzado desde Git Bash, MSYS convirtió `/usage` en `C:/Program Files/Git/usage` y el CLI lo trató como una pregunta, generando un turno: usa `orq cuota --proveedor claude`, PowerShell o `MSYS_NO_PATHCONV=1`.

Aplica un timeout acotado y comprueba que devuelve el informe del comando. La combinación depende de versión y autenticación: si intenta tratarlo como una pregunta, no ofrece los campos o falla, no encadenes generaciones intentando que el modelo adivine su cuota.

En `usage_report`, distinguir:

- `session`: tokens/coste de la conversación, **no saldo de suscripción**.
- `rate_limits.limits[]`: medidores de cuota.
- `rate_limits.extra_usage`: uso adicional, presupuesto distinto.

Cada medidor documentado tiene `kind`, `group`, `percent` (consumido), `resets_at` (ISO 8601 o null), `scope` opcional, `severity` e `is_active`. Conserva las filas globales y específicas de modelo/superficie. `is_active` identifica una selección para la UI, no la única restricción aplicable. No fijes un catálogo de nombres de medidor.

`usage_report` es una interfaz reciente y experimental: documentada desde Agent SDK v0.3.273. Requiere credenciales de claude.ai con datos de plan o acceso de perfil; tokens solo de inferencia pueden no exponerla. `rate_limits: null`, `limits: null`, una lista vacía o campo ausente **no prueban capacidad ilimitada**.

### Telemetría complementaria

Si ya está disponible la entrada JSON de la status line, lee `rate_limits.five_hour` y `rate_limits.seven_day`, con `used_percentage` y `resets_at` en Unix segundos. Los campos pueden aparecer solo después de una respuesta API; no hagas una generación solo para rellenar una barra. Este esquema no sustituye un desglose completo por modelo. No sobrescribas la status line del usuario para instalarlo sin que forme parte del encargo.

Los eventos `rate_limit_event` del SDK pueden señalar `allowed`, `allowed_warning` o `rejected`. Úsalos para reaccionar y refrescar; no interpretes escalas de campos no documentadas como porcentajes (en 2.1.318 aparece `unifiedWindows.*.utilization` con valores como `0.07`, sin documentar). La ausencia de eventos no implica cuota libre.

Si no hay acceso programático fiable, pide al usuario la lectura actual de `/usage` o de **https://claude.ai/settings/usage**, incluidos resets y medidores por modelo. Una respuesta `Showing last-known usage` puede tener hasta 60 minutos: conserva su antigüedad. Un límite de consulta de `/usage` no demuestra un límite de generación.

## Codex

### Ruta principal: app-server, sin generar un turno

Comprueba `codex app-server --help`. Abre su transporte stdio documentado con el mismo entorno de autenticación que usará el trabajador. Intercambia mensajes JSONL, esperando la respuesta a cada ID; no envíes todo y cierres stdin antes de recibir resultados.

1. Envía la inicialización:

```json
{"id":1,"method":"initialize","params":{"clientInfo":{"name":"orquestador-quota","version":"1.0.0"}}}
```

2. Tras su respuesta satisfactoria, notifica y consulta:

```jsonl
{"method":"initialized","params":{}}
{"id":2,"method":"account/rateLimits/read"}
```

3. Lee la respuesta `id: 2`, gestiona errores y conserva los datos. No hace falta `thread/start` ni `turn/start`. Cierra el proceso de consulta y sus recursos al terminar; limita a 30 segundos la consulta y no dejes un servidor auxiliar huérfano.

Comprobado con Codex CLI 0.166.0 (2026-11-05): `rateLimitsByLimitId.codex` con ventanas de 300 y 10080 minutos. La respuesta puede incluir `rateLimitResetCredits` (reinicios gratuitos de límites): son un recurso del usuario; no los consumas ni los cuentes como capacidad sin su autorización explícita. `config/read` en la misma conexión devuelve la configuración efectiva, útil para comprobar modelo y esfuerzo.

La respuesta incluye `rateLimits` y puede incluir `rateLimitsByLimitId`. Prefiere el mapa completo cuando existe; la vista antigua puede mostrar un solo presupuesto. Conserva `limitId`/`limitName` como identidad del presupuesto, no como ID de modelo.

Cada ventana `primary`/`secondary` expone:

```json
{"usedPercent":31,"windowDurationMins":300,"resetsAt":1793400000}
```

Ejemplo ilustrativo, no una lectura real. `resetsAt` es Unix segundos. Descubre la duración: **no asumas que primary siempre son cinco horas ni que secondary siempre es semanal**. Una duración o reset null es desconocido. Los planes y ventanas pueden variar.

`account/rateLimits/updated` permite actualizar durante sesiones app-server existentes. Es una actualización parcial: combina con el último snapshot según el esquema de esa versión o vuelve a consultar ante ambigüedad. Campos recientes como `ordinaryUsageAllowed`, `normalModelSlug` o `spendControlReached` solo se interpretan si están presentes y documentados para el binario. Un bloqueo explícito prevalece sobre una estimación de recuperación por reloj; refresca tras el reset.

Para descubrir modelos y esfuerzos, en la misma conexión inicializada:

```json
{"id":3,"method":"model/list","params":{"limit":20,"includeHidden":false}}
```

Recorre la paginación y consulta `supportedReasoningEfforts`. El catálogo de modelos no es una tabla de saldos ni demuestra que cada modelo tenga cuota independiente.

### Alternativas y diferencias importantes

- Consulta humana: `/status` en el CLI o **https://chatgpt.com/codex/settings/usage**.
- `codex exec --json` aporta eventos y tokens; no presupongas que expone toda la cuota. `turn.completed.usage` no es porcentaje de suscripción.
- `account/usage/read` y el comando `/usage` de Codex pueden informar actividad de tokens: no sustituyen `account/rateLimits/read`.
- Logs locales pueden contener snapshots antiguos; no los presentes como consulta actual ni busques en archivos de credenciales.

## Kimi

`orq cuota --proveedor kimi` arranca una instancia temporal de `kimi web --no-open` en `127.0.0.1` y un puerto libre, lee el token del servidor local de su salida de arranque (solo en memoria, sin registrarlo), consulta `GET /api/v1/oauth/usage` y cierra el árbol de procesos. No genera turnos (arranque ~1,5 s y respuesta ~1 s en la prueba del 2026-11-05) y el propio CLI gestiona y renueva su sesión OAuth: el orquestador no lee credenciales. La API REST local es experimental en 2.4.1.

Respuesta: `data.kind` (`ok` o `error`, aunque el HTTP sea 200) y `data.quota.usages` con `limit5h`, `limit7d`, `monthTotal` y `monthCode` según el plan, cada una con `usedRatio` (0-1) y `resetAt`; `extraUsage` es saldo adicional, no cuota incluida. Todas se asignan al presupuesto `kimi-suscripcion` y cuenta la de menor restante. `kind: error`, un fallo de arranque o una respuesta sin ventanas reconocibles significan cuota desconocida, nunca libre.

`kimi -p "/usage"` no ejecuta el comando: se lo envía al agente y consume un turno; no lo uses. Los `usage.record` del registro de sesión y el comando `usage` del modo ACP son tokens de ejecución, no porcentaje de cuota. Si la API local fallase, la alternativa es la lectura manual de `/usage` en la TUI: `orq cuota --presupuesto kimi-suscripcion --restante <pct> --fuente "kimi /usage"`.

## Antigravity

### Ruta principal: `agy -p "/usage" --output-format json`, sin generar un turno

```sh
agy -p "/usage" --output-format json
```

Comprobado con Antigravity CLI 1.5.14 (2026-11-21) lanzado con argv directo, sin shell intermedio: el propio CLI responde el comando sin generar turno (`num_turns: 0`, tokens 0) y devuelve `command.name: "usage"` con `command.data.groups[]`. No lo envíes dentro de una sesión `--input-format stream-json` (el modo streaming rechaza `/usage` con error) ni a través de Git Bash sin `MSYS_NO_PATHCONV=1` (MSYS reescribe `/usage` como ruta).

Cada grupo expone `name`, `description` y `buckets[]`, y cada bucket trae `id`, `window` (`"5h"` o `"weekly"`), `remaining_fraction` (`0..1`) y `reset_time` (ISO 8601 UTC). `orq cuota --proveedor antigravity` normaliza el nombre de cada grupo a `limit_id` y lo asigna a su presupuesto en `proveedores.json`:

- `Gemini Models` → `limit_id: "gemini-models"` → presupuesto `antigravity-gemini` (`gemini-4-neon`, `gemini-4-hydrogen`, `gemini-3.8-flash`, `gemini-pro-orchestrator-neon`; ventanas de 5 h y semanal).
- `Gemini 4 Argon` → `limit_id: "gemini-4-argon"` → presupuesto `antigravity-argon` (ventana semanal separada en planes Google AI Pro; en Google AI Ultra Argon comparte el grupo `Gemini Models`, así que en Ultra conviene apuntar `gemini-4-argon` a `["antigravity-gemini"]`).
- `Claude and GPT models` → `limit_id: "claude-and-gpt-models"` → presupuesto `antigravity-3p` (`claude-opus-5-5`, `claude-sonnet-5-5`, `gpt-oss-120b`; ventanas de 5 h y semanal).

Cuando una ventana de Antigravity trae `restante_pct: 100` y `reset: null`, `orq cuota` y `orq capacidad` la marcan con `sin_empezar: true`. El reset se fija al empezar a usar la ventana. Antes de relanzar otra tarea pesada en un grupo pequeño como `antigravity-3p`, refresca su cuota con `orq cuota --proveedor antigravity --capacidad <scratch>/capacidad.json`, incluso tras un fallo de permisos. Un intento fallido puede consumir cuota.

En la sesión observada con `agy` 1.5.31, `/usage` no devolvió el grupo de Argon, de modo que `antigravity-argon` quedó sin ventanas. Consulta el [desajuste de catálogo observado](cli.md#comprobaciones-de-capacidad) antes de atribuir la ausencia al plan o a un cambio de ID.

Cualquier grupo nuevo no declarado aparece como aviso. Los créditos extra de pago (`AI credits` / `useG1Credits` / `/credits`) tienen un presupuesto separado de la cuota incluida. Los perfiles `agy-sin-sandbox.json`, `agy-trabajador.json` y `agy-revisor.json` que aplica `orq lanzar` fijan `useG1Credits: false`. Si la consulta falla, devuelve `status != "SUCCESS"` o devuelve una respuesta sin grupos, la cuota queda desconocida.

Alternativa manual: `/usage` (o `/quota`) en la TUI de `agy`, registrando cada grupo con `orq cuota --presupuesto antigravity-gemini --restante <pct> --fuente "agy /usage"` (y análogamente para `antigravity-argon` y `antigravity-3p`). Los campos `usage.*_tokens` del modo headless son tokens de ejecución, no porcentaje de cuota.

## Si falta visibilidad

Intenta una ruta automática compatible y luego una alternativa disponible. Si ninguna funciona, informa de qué proveedor queda desconocido y pide una lectura concreta del panel. Continúa trabajo ya en curso y tareas de coordinación que no requieran nuevas tandas; no lances una batería de agentes sobre una suposición de cuota.

Con una sola suscripción conocida, usa ese presupuesto si mantiene las reservas y no compromete el cierre del orquestador. Si el usuario prefiere continuar sin telemetría completa, registra esa decisión, usa tandas pequeñas y no prometas evitar el agotamiento. No rebajes modelos solo por falta de datos.

## Fuentes oficiales

Consultadas al redactar la skill (2026-10-30); verifica compatibilidad local:

- Claude SDK, `SDKUsageReport`: https://code.claude.com/docs/en/agent-sdk/typescript
- Claude status line: https://code.claude.com/docs/en/statusline
- Claude cuotas y caché: https://code.claude.com/docs/en/costs
- Codex app-server y modelos: https://developers.openai.com/codex/app-server
- Kimi Code: https://moonshotai.github.io/kimi-code/
- Codex modo no interactivo: https://developers.openai.com/codex/non-interactive-mode
- Codex precios y ventanas: https://developers.openai.com/codex/pricing
- Antigravity `/usage` y cuotas: https://antigravity.google/docs/cli/commands/usage
- Antigravity planes y límites: https://antigravity.google/docs/plans
