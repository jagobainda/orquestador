import json
import sqlite3
from contextlib import closing

from harness import Pair, TESTS, pretty, read_json


def absent_history_p017(py, rs):
    assert "file:history.sqlite3" not in rs
    assert json.loads(py.pop("file:history.sqlite3"))["user_version"] == [[3]]


def review_author_exclusion(py, _rs):
    selection = json.loads(py["stdout"])
    candidates = selection["candidatos"]
    author = next(candidate for candidate in candidates if candidate["ref"] == "sim/a")
    assert author["excluido"] is None and author["clase"] == 1 and author["cuota"] == "normal"
    candidates.remove(author)
    candidates.append({"ref": "sim/a", "excluido": "mismo modelo que un autor de la tarea"})
    for field in ("motivo", "explicacion"):
        assert "misma gama que sim/c, sim/a:" in selection[field]
        selection[field] = selection[field].replace("misma gama que sim/c, sim/a:", "misma gama que sim/c:")
    py["stdout"] = pretty(selection) + "\n"


def diagnostic(py_phrase, rust_phrase, channel="stderr"):
    def compare(py, rs):
        assert py_phrase in py[channel], py
        assert rust_phrase in rs[channel] and "Traceback" not in rs[channel], rs
        assert py[channel] != rs[channel]
        if channel == "stderr":
            assert len(rs[channel].splitlines()) <= 12
        del py[channel], rs[channel]
    return compare


def global_cases(suite):
    pair = Pair(suite, "global")
    pair.run("P-001-028-help", ["--help"], transform=diagnostic("python scripts/orq.py", "Uso: orq", "stdout"),
             expected_code=0)
    pair.run("P-190-select-help", ["seleccionar", "--help"], transform=diagnostic(
        "--sin-sandbox-autorizado", "--forzar", "stdout"), expected_code=0)
    pair.run("P-155-record-help", ["registrar", "--help"], transform=diagnostic(
        "--datos", "resultado: exito|parcial|fallo, confianza (0–1)", "stdout"), expected_code=0)
    pair.run("P-003-no-command", [], transform=diagnostic("required", "orden"), expected_code=2)
    pair.run("P-004-invalid-choice", ["comando", "--proveedor", "claude", "--modelo", "opus", "--rol", "jefe",
             "--repo", "{dir}"], transform=diagnostic("invalid choice", "jefe"), expected_code=2)
    pair.run("P-004-invalid-int", ["historial", "--ultimos", "x"],
             transform=diagnostic("invalid int", "valor no válido"), expected_code=2)
    pair.run("P-198-missing-slash", ["capacidad", "--orquestador", "claude", "--capacidad", "{dir}/cap"],
             transform=diagnostic("ValueError", "--orquestador debe tener la forma proveedor/modelo"), expected_code=1)
    pair.run("P-013-invalid-json", ["validar-plan", "-"], "{broken",
             transform=diagnostic("JSONDecodeError", "JSON no válido"), expected_code=1)
    pair.run("P-054-056-precedence", ["cuota", "--presupuesto", "codex-suscripcion", "--proveedor", "missing",
                                      "--restante", "105.25", "--hora", "arbitraria"], expected_code=0)
    for side in pair.sides:
        (side.path / "plan.json").write_text("{}", encoding="utf-8")
    pair.run("P-013-file", ["validar-plan", "{dir}/plan.json"], expected_code=0)
    for side in pair.sides:
        policy = read_json(side.path / "policy.json")
        policy["seleccion"]["peso_fuente"]["trabajador"] = 1
        (side.path / "policy.json").write_text(pretty(policy), encoding="utf-8")
    pair.run("P-006-034-200-invalid-policy-before-cancel", ["cancelar", "--meta", "{dir}/m"], expected_code=2)
    policy["seleccion"]["peso_fuente"].pop("trabajador")
    policy["modelos_prohibidos"].append({"patron": "claude/claude-opus-5-5", "motivo": "prueba"})
    for side in pair.sides:
        (side.path / "policy.json").write_text(pretty(policy), encoding="utf-8")
    pair.run("P-035-forbidden-model", ["validar"], expected_code=2)
    task = read_json(TESTS / "selection/casos.json")[0]["args"][2]
    for i, args in enumerate((["stats"], ["historial"], ["modelo", "listar"],
                              ["seleccionar", "--tarea", task],
                              ["seleccionar", "--tarea", task, "--registrar"])):
        fresh = Pair(suite, f"read{i}", "selection")
        fresh.run(f"P-017-135-196-202-{i}", args, transform=absent_history_p017, expected_code=int(i == 4))


def register(pair, name, kind, data, **kwargs):
    return pair.run(name, ["registrar", kind, "--datos", "-"], json.dumps(data), **kwargs)


def close_by_task_difference(py, rs):
    assert json.loads(py["stdout"]) == {"ok": True}
    assert rs["code"] == 2 and rs["stdout"] == ""
    assert "no hay ninguna asignación en estado lanzado para la tarea 'T' y el proveedor 'sim'" in rs["stderr"]
    db = json.loads(py.pop("file:history.sqlite3"))
    state_column = next(column[0] for column in db["asignaciones/columns"] if column[1] == "estado")
    assert db["asignaciones/rows"][0][state_column] == "terminado"
    assert "file:history.sqlite3" not in rs
    py.update(code=2, stdout="", stderr=rs["stderr"])


def record_cases(suite):
    pair = Pair(suite, "records", "selection")
    task = {"ejecucion_id": "E1", "id": "T", "rol": "implementacion", "complejidad": 2,
            "criticidad": "media", "categorias": ["diseño"]}
    for side in pair.sides:
        policy = read_json(side.path / "policy.json")
        policy["taxonomia"]["diseño"] = []
        (side.path / "policy.json").write_text(pretty(policy), encoding="utf-8")
    register(pair, "P-157-fk", "tarea", task, transform=diagnostic("IntegrityError", "error:"), expected_code=1)
    register(pair, "P-154-run", "ejecucion", {"id": "E1", "orquestador_proveedor": "sim",
                                             "orquestador_modelo": "a"}, expected_code=0)
    register(pair, "P-166-long-text", "tarea", dict(task, descripcion="ñ" * 201), expected_code=2)
    register(pair, "P-166-secret", "tarea", dict(task, descripcion="clave sk-" + "a1" * 10), expected_code=2)
    encoded, _ = register(pair, "P-169-205-escaped-categories", "tarea", task, expected_code=0)
    assert json.loads(encoded["file:history.sqlite3"])["tareas/rows"][0][3] == '["dise\\u00f1o"]'
    assignment = {"ejecucion_id": "E1", "tarea_id": "T", "proveedor": "sim", "modelo": "a", "adaptador": "otro"}
    register(pair, "P-160-free-adapter", "asignacion", assignment, expected_code=0)
    closure = {"asignacion_id": 1, "estado": "terminado", "duracion_s": 12.5, "codigo_salida": 7,
               "metricas": {"cuota": []}, "evidencias": ["diseño"]}
    register(pair, "P-161-close", "cierre", closure, expected_code=0)
    def patch_close_p197(py, rs):
        key = "file:history.sqlite3"
        cols = json.loads(py[key])["asignaciones/columns"]
        rows = [json.loads(result[key])["asignaciones/rows"][0] for result in (py, rs)]
        snapshot = json.loads(py[key])
        for name, value in (("duracion_s", 12.5), ("codigo_salida", 7), ("evidencias", '["diseño"]'),
                            ("metricas", '{"cuota": []}')):
            index = next(col[0] for col in cols if col[1] == name)
            assert rows[0][index] is None
            snapshot["asignaciones/rows"][0][index] = value
        py[key] = pretty(snapshot)
    register(pair, "P-162-197-omitted", "cierre", {"asignacion_id": 1, "estado": "fallido",
             "fin": "2099-01-02T00:00:00+00:00"}, transform=patch_close_p197, expected_code=0)
    register(pair, "P-161-close-by-task", "cierre",
             {"tarea_id": "T", "proveedor": "sim", "estado": "terminado"},
             python_args=["registrar", "cierre", "--datos", '{"asignacion_id": 1, "estado": "terminado"}'],
             expected_code=0,
             transform=close_by_task_difference)
    register(pair, "P-197-explicit-null", "cierre", {**dict.fromkeys(closure), "asignacion_id": 1,
             "estado": "fallido", "fin": "2099-01-03T00:00:00+00:00", "causa_fallo": "infraestructura"},
             expected_code=0)
    def operational_only_p191(py, rs):
        assert py["stdout"] == "[]\n"
        py["stdout"] = pretty([{"proveedor": "sim", "modelo": "a", "version": None, "categoria": "diseño",
            "tareas": 0, "n_eff": 0.0, "media": 0.5, "lcb": 0.025, "fiabilidad": None,
            "duracion_mediana_s": None, "cuota_mediana": {}, "complejidad_media": None,
            "contradicciones": 0, "fuentes": [], "fallos_operativos": 1}]) + "\n"
    pair.run("P-191-operational", ["stats", "--json"], transform=operational_only_p191, expected_code=0)
    register(pair, "P-191-mixed-assignment", "asignacion", assignment, expected_code=0)
    register(pair, "P-191-mixed-close", "cierre", {"tarea_id": "T", "proveedor": "sim", "estado": "terminado"},
             python_args=["registrar", "cierre", "--datos", '{"asignacion_id": 2, "estado": "terminado"}'],
             expected_code=0)
    register(pair, "P-191-mixed-score", "evaluacion", {"asignacion_id": 2, "fuente": "usuario", "confianza": 1,
             "resultado": "exito", "fecha": "2099-01-01T00:00:00+00:00"}, expected_code=0)
    for side in pair.sides:
        with closing(sqlite3.connect(side.path / "history.sqlite3")) as db:
            db.execute("UPDATE tareas SET categorias=?", ('["diseño"]',))
            db.execute("UPDATE asignaciones SET estado='lanzado' WHERE id=1")
            db.commit()
    scored, _ = pair.run("P-205-unescaped", ["stats", "--json"], expected_code=0)
    scored_row, = json.loads(scored["stdout"])
    assert scored_row["categoria"] == "diseño" and scored_row["fallos_operativos"] == 0
    for side in pair.sides:
        with closing(sqlite3.connect(side.path / "history.sqlite3")) as db:
            db.execute("UPDATE asignaciones SET estado='fallido' WHERE id=1")
            db.commit()
    def mixed_p191(py, rs):
        assert "TypeError" in py["stderr"] and py["stdout"] == ""
        py.update(code=0, stderr="", stdout=pretty([dict(scored_row, fallos_operativos=1)]) + "\n")
    pair.run("P-191-mixed", ["stats", "--json"], transform=mixed_p191, expected_code=1)

