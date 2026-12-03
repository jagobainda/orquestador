import json
import os
import shutil
import sqlite3
import time
from contextlib import closing
from pathlib import Path

from differences import diagnostic, register
from harness import Pair, TESTS, pretty, read_json
from providers import assignment, command, expected_command, projected_argv


def selection_edges(suite):
    pair = Pair(suite, "selection-edges", "selection")
    task = {"id": "T", "rol": "implementacion", "complejidad": 1, "criticidad": "baja",
            "categorias": ["documentacion"], "verificable": True, "reversible": True}
    register(pair, "explore-run", "ejecucion", {"id": "E", "orquestador_proveedor": "sim",
                                             "orquestador_modelo": "a"}, expected_code=0)
    for side in pair.sides:
        config = read_json(side.path / "providers.json")
        config["proveedores"][0]["modelos"][2]["gama"] = "ligero"
        (side.path / "providers.json").write_text(pretty(config), encoding="utf-8")
    args = ["seleccionar", "--tarea", "-", "--capacidad", "{capacidad}"]
    for i in range(5):
        py, _ = pair.run(f"P-201-ratio-{i}", args + ["--ejecucion", "E", "--registrar"],
                         pretty(dict(task, id=f"T{i}")), expected_code=0)
        assert json.loads(py["stdout"])["exploracion"] is (i == 4)
    py, _ = pair.run("P-201-no-execution", args, pretty(task), expected_code=0)
    assert not json.loads(py["stdout"])["exploracion"]
    py, _ = pair.run("P-152-no-choice", args + ["--excluir", "sim/a,sim/b,sim/c"], pretty(task), expected_code=0)
    assert json.loads(py["stdout"])["elegido"] is None
    for label, overrides in (("numeric-id", {"id": 13}), ("decimal", {"complejidad": 2.5}),
                             ("invalid-fields", {"criticidad": "bad", "categorias": ["missing"]})):
        pair.run("P-133-" + label, args, pretty(dict(task, **overrides)))
    pair.run("P-138-198-failure-without-colon", args + ["--fallo", "sim/a"], pretty(task),
             transform=diagnostic("ValueError", "--fallo"), expected_code=1)
    pair.run("P-170-type", ["registrar", "fin-ejecucion", "--datos", "-"], "[]",
             transform=diagnostic("TypeError", "error:"), expected_code=1)
    register(pair, "P-156-validation-order", "tarea",
             dict(task, ejecucion_id="E", criticidad="bad", categorias=["missing"]), expected_code=2)


def config_edges(suite):
    pair = Pair(suite, "config-edge")
    args = command("claude") + ["--orquestador", "claude", "--add-dir", r"relative\subdir"]
    pair.run("P-012-090-repr", args, expected_code=2)
    for side in pair.sides:
        (side.path / "b").write_bytes(b"fixture")
    def validation_before_brief_p107(py, rs):
        assert py.pop("file:m.brief.md") and "file:m.brief.md" not in rs
    pair.run("P-107-invalid-repo", ["lanzar", "--proveedor", "kimi", "--modelo", "kimi-code/k3.1-pro",
             "--rol", "implementacion", "--repo", "relative", "--brief", "{dir}/b", "--meta", "{dir}/m.json"],
             transform=validation_before_brief_p107, expected_code=2)
    for side in pair.sides:
        (side.path / "providers.json").unlink()
    pair.run("P-034-missing-config", ["validar"], expected_code=2)
    for side in pair.sides:
        (side.path / "providers.json").write_bytes(b'{"x": ]')
    pair.run("P-034-invalid-json", ["validar"], transform=diagnostic("JSON no válido", "JSON no válido"),
             expected_code=2)


def default_routes(suite):
    pair = Pair(suite, "default-routes")
    for side in pair.sides:
        root = side.path / "data"
        root.mkdir()
        for name in ("proveedores.json", "politica.json"):
            shutil.copyfile(suite.script.parents[1] / name, root / name)
    def data_root_lock_adr_0004(py, rs):
        assert rs.pop("file:data/data.lock") == ""
    pair.run("P-019-default-config", ["validar"], transform=data_root_lock_adr_0004, expected_code=0,
             defaults=("--config", "--politica"))
    def history_route_p021(py, rs):
        py["file:data/historico.sqlite3"] = py.pop("file:unused.sqlite3")
    pair.run("P-018-021-default-history", ["registrar", "ejecucion", "--datos", "-"],
             pretty({"id": "E", "orquestador_proveedor": "sim", "orquestador_modelo": "a"}),
             transform=history_route_p021, expected_code=0, defaults=("--db",))


def windows_shim(suite):
    if os.name != "nt":
        return
    pair = Pair(suite, "shim")
    for side in pair.sides:
        bin_dir = side.path / "empty"
        (bin_dir / "claude.cmd").write_bytes(b"@echo shim-fixture\r\n")
        delegate = bin_dir / "node_modules/@anthropic-ai/claude-code/bin/claude.exe"
        delegate.parent.mkdir(parents=True)
        shutil.copyfile(suite.bin_dir / "claude.exe", delegate)
        config = read_json(side.path / "providers.json")
        for provider in config["proveedores"]:
            provider["habilitado"] = provider["id"] == "claude"
        (side.path / "providers.json").write_text(pretty(config), encoding="utf-8")
        (side.path / "b").write_bytes(b"brief")
    def delegate_p023(py, rs):
        result = json.loads(py["stdout"])
        probe = result["claude"]["claude-cli"]
        assert probe["version"] == "shim-fixture"
        probe["version"] = "claude 9.9.9 (falso)"
        py["stdout"] = pretty(result) + "\n"
    pair.run("P-023-029-native-delegate", ["comprobar"], transform=delegate_p023, expected_code=0)
    pair.run("P-024-metachar", command("claude", "lanzar") +
             ["--brief", "{dir}/b", "--meta", "{dir}/m", "--add-dir", "{dir}/a&b"], expected_code=2)
    pair.run("P-093-094-comando-metachar", command("claude") + ["--add-dir", "{dir}/a&b"],
             transform=expected_command(suite, "claude"), expected_code=0)


def lifecycle(suite):
    pair = Pair(suite, "callback")
    pair.fake_path()
    assignment(pair)
    for side in pair.sides:
        (side.path / "b").write_text("breve", encoding="utf-8")
        side.env["PARITY_CALLBACK_MARKER"] = str(side.path / "child-finished")
        with closing(sqlite3.connect(side.path / "history.sqlite3")) as db:
            db.execute("CREATE TRIGGER reject_pid BEFORE UPDATE OF pid ON asignaciones "
                       "BEGIN SELECT RAISE(ABORT,'fixture-callback'); END")
            db.commit()
    args = command("codex", "lanzar") + ["--brief", "{dir}/b", "--meta", "{dir}/meta.json",
                                         "--salida", "{dir}/out", "--asignacion", "1"]
    def cleanup_p128_p195(py, rs):
        assert py["code"] == rs["code"] == 1
        diagnostic("fixture-callback", "fixture-callback")(py, rs)
        for obj in (py, rs):
            doc = json.loads(obj["file:meta.json"])
            assert doc["estado"] == "en_curso" and type(doc["pid"]) is int and doc["pid"] > 0
            doc["pid"] = "<P-112-pid>"
            if obj is py:
                projected_argv(suite, "codex", doc["argv"])
            obj["file:meta.json"] = pretty(doc).replace("\n", os.linesep)
        until = time.monotonic() + 6
        marker = pair.sides[0].path / "child-finished"
        while not marker.exists() and time.monotonic() < until:
            time.sleep(0.05)
        assert marker.read_bytes() == b"done"
        assert not (pair.sides[1].path / "child-finished").exists()
        if "file:child-finished" in py:
            assert py.pop("file:child-finished") == "done"
    pair.run("P-128-195-callback-cleanup", args, transform=cleanup_p128_p195, expected_code=1)
    pair.run("P-106-missing-assignment", [*args[:-1], "300"], expected_code=2)
    pair.run("P-108-native-launch", command("claude", "lanzar") + ["--orquestador", "claude",
             "--brief", "{dir}/b", "--meta", "{dir}/meta.json"], expected_code=1)


def existing_database(suite):
    pair = Pair(suite, "database")
    pair.fake_path()
    assignment(pair)
    counters = []
    for side in pair.sides:
        db_path = side.path / "history.sqlite3"
        with closing(sqlite3.connect(db_path)) as db:
            db.execute("CREATE TRIGGER reject_task AFTER INSERT ON tareas BEGIN "
                       "UPDATE ejecuciones SET estado='uncommitted'; SELECT RAISE(FAIL,'fixture-write'); END")
            db.commit()
        counters.append(db_path.read_bytes()[24:28])
    pair.run("P-087-202-existing-db", command("claude") + ["--orquestador", "claude"], expected_code=0)
    for i, side in enumerate(pair.sides):
        assert ((side.path / "history.sqlite3").read_bytes()[24:28] != counters[i]) == (i == 0)
    task = dict(read_json(TESTS / "selection/historico.json")[1][1], id="rolled-back")
    register(pair, "P-167-168-rollback", "tarea", task,
             transform=diagnostic("IntegrityError: fixture-write", "fixture-write"), expected_code=1)
    for side in pair.sides:
        uri = (side.path / "history.sqlite3").as_uri() + "?mode=ro&immutable=1"
        with closing(sqlite3.connect(uri, uri=True)) as db:
            assert db.execute("SELECT id FROM tareas").fetchall() == [("H1",)]
            assert db.execute("SELECT estado FROM ejecuciones").fetchone() == ("en_curso",)
    def sidecars_p202(py, rs):
        py["sidecars"], rs["sidecars"] = (side.sidecars() for side in pair.sides)
    pair.run("P-202-read-only-sidecars", ["historial", "--json"], transform=sidecars_p202, expected_code=0)

