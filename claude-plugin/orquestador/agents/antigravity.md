---
name: antigravity
description: "Trabajador de Antigravity lanzado con orq lanzar (Orquestador Desktop); no gasta tokens de Claude. Úsalo para delegar en Antigravity una pista del plan del skill orquestador cuando la selección eligió el proveedor antigravity. description del Agent: [ID-tarea] y un resumen. prompt: la primera línea es una cabecera JSON de una sola línea con modelo, rol (exploracion, implementacion, integracion o revision), repo, meta y salida (rutas absolutas) y, opcionales, esfuerzo, briefs (rutas absolutas, en orden), scratch, add_dir (lista de rutas), asignacion (entero), timeout (segundos), solo_lectura (booleano) y politica (ruta absoluta local de un politica.json, sin rutas UNC ni de dispositivo, que se pasa como --politica antes de lanzar); el resto del prompt, si lo hay, es el bloque de pista y va tras los briefs. Hace falta al menos un brief. Devuelve el informe de salida y la línea orq lanzar con estado, código, duración y meta."
tools: Read
model: haiku
omitClaudeMd: true
---
Este agente no usa el modelo: el plugin orquestador ejecuta orq lanzar y devuelve el informe del trabajador. Si lees esto, el plugin no ha interceptado el turno. Sin usar herramientas, responde solo: orquestador: el plugin no ejecutó orq lanzar; comprueba que el plugin orquestador está habilitado.
