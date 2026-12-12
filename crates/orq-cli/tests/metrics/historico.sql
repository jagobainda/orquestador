INSERT INTO ejecuciones (id, fecha, orquestador_proveedor, orquestador_modelo, estado) VALUES
  ('E3', '2026-12-13T00:00:00+00:00', 'sim', 'a', 'en_curso'),
  ('E1', '2026-12-01T10:00:00+00:00', 'sim', 'a', 'terminada'),
  ('E2', '2026-12-12T23:59:59+00:00', 'sim', 'a', 'cancelada');

INSERT INTO tareas (ejecucion_id, id, rol, categorias, complejidad, criticidad) VALUES
  ('E1', 'X1', 'exploracion', '["investigacion"]', 1, 'baja'),
  ('E1', 'I1', 'implementacion', '["implementacion"]', 3, 'media'),
  ('E1', 'I2', 'implementador', '["implementacion"]', 2, 'media'),
  ('E1', 'R1', 'revision', '["revision"]', 2, 'media'),
  ('E1', 'G1', 'integrador', '["implementacion"]', 2, 'media'),
  ('E2', 'T1', 'auditoria', '["revision"]', 2, 'media'),
  ('E2', 'T2', 'revisor', '["revision"]', 2, 'media'),
  ('E2', 'T3', 'implementacion', '["implementacion"]', 2, 'media');

INSERT INTO asignaciones (id, ejecucion_id, tarea_id, intento, proveedor, modelo, adaptador, inicio, duracion_s, estado, causa_fallo) VALUES
  (1, 'E1', 'X1', 1, 'sim', 'a', 'simulado', '2026-12-01T10:01:00+00:00', 10.0, 'terminado', NULL),
  (2, 'E1', 'I1', 1, 'sim', 'a', 'simulado', '2026-12-01T10:02:00+00:00', 20.3, 'fallido', 'cuota'),
  (3, 'E1', 'I1', 2, 'sim', 'b', 'simulado', '2026-12-01T10:03:00+00:00', 30.0, 'terminado', NULL),
  (4, 'E1', 'I2', 1, 'sim', 'a', 'simulado', '2026-12-01T10:04:00+00:00', NULL, 'terminado', NULL),
  (5, 'E1', 'R1', 1, 'sim', 'c', 'simulado', '2026-12-01T10:05:00+00:00', 5.0, 'terminado', NULL),
  (6, 'E1', 'G1', 1, 'sim', 'a', 'simulado', '2026-12-01T10:06:00+00:00', 7.5, 'terminado', NULL),
  (7, 'E1', 'T1', 1, 'sim', 'a', 'simulado', '2026-12-01T10:07:00+00:00', 999.0, 'fallido', 'cuota'),
  (8, 'E2', 'T1', 1, 'sim', 'a', 'simulado', '2026-12-12T23:59:59+00:00', 100.04, 'timeout', 'infraestructura'),
  (9, 'E2', 'T2', 1, 'sim', 'b', 'simulado', '2026-12-12T23:59:59+00:00', NULL, 'cancelado', 'permisos'),
  (10, 'E2', 'T3', 1, 'sim', 'c', 'simulado', '2026-12-12T23:59:59+00:00', NULL, 'lanzado', NULL);

INSERT INTO evaluaciones (asignacion_id, fecha, fuente, confianza, resultado, correcciones, intervenciones_humanas) VALUES
  (3, '2026-12-01T11:00:00+00:00', 'revision', 0.8, 'parcial', 0, 0),
  (4, '2026-12-01T11:00:00+00:00', 'revision', 0.8, 'exito', 0, 0),
  (3, '2026-12-01T11:00:00+00:00', 'usuario', 1.0, 'exito', 2, 1),
  (1, '2026-12-01T11:00:00+00:00', 'orquestador', 0.6, 'exito', 1, 0),
  (7, '2026-12-01T11:00:00+00:00', 'revision', 0.8, 'fallo', 5, 5),
  (8, '2026-12-13T00:10:00+00:00', 'revision', 0.8, 'fallo', 0, 0);
