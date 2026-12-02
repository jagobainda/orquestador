import json
import os
import shutil
import sqlite3
import sys
from contextlib import closing
from datetime import datetime
from pathlib import Path
from uuid import UUID

from harness import HERE, SUFFIX, TESTS, Pair, pretty, read_json
from differences import register


ARGV_ROWS = {"claude": "P-094", "codex": "P-095-194", "kimi": "P-096-020", "antigravity": "P-097-020"}
MODELS = {"claude": "opus", "codex": "gpt-6.1-sol", "kimi": "kimi-code/k3.1-pro",
          "antigravity": "gemini-4-neon", "sim": "a"}
RUN = "6f1d3c1e-5b7a-4c2d-9e8f-0a1b2c3d4e5f"
SESSION = "22222222-2222-4222-8222-222222222222"


def command(provider, action="comando"):
    return [action, "--proveedor", provider, "--modelo", MODELS[provider], "--rol", "implementacion",
            "--repo", "{dir}"]


def projected_argv(suite, provider, argv):
    if provider == "codex":
        assert argv[1] == "exec"
        argv.insert(2, "--json")
        if argv[-3:] == ["-o", None, "-"]:
            del argv[-3:-1]
    elif provider == "claude":
        k = argv.index("--output-format") + 1
        assert argv[k] == "json"
        argv[k:k+1] = ["stream-json", "--verbose"]
    elif provider in ("kimi", "antigravity"):
        k = argv.index("--agent-file" if provider == "kimi" else "--settings") + 1
        original = Path(argv[k])
        assert original.parent == suite.script.parents[1] / "plantillas"
        argv[k] = str(Path("{dir}") / "data/resources" / suite.version / provider / original.name)
    elif provider == "sim":
        assert argv[:2] == [sys.executable, str(suite.script.parent / "tests/trabajador_simulado.py")]
        argv[:2] = [str(suite.bin_dir / ("simulado" + SUFFIX))]


def expected_command(suite, provider):
    def compare(py, rs):
        payload = json.loads(py["stdout"])
        assert py["stdout"] == pretty(payload) + "\n"
        projected_argv(suite, provider, payload["argv"])
        py["stdout"] = pretty(payload) + "\n"
    return compare


def probes(suite):
    pair = Pair(suite, "protocols")
    pair.fake_path()
    for side in pair.sides:
        side.env["ORQ_A13_RESPUESTAS"] = str(side.path)
        limits = [{"kind": "five_hour", "percent": 19}, {"kind": "opus", "scope": "opus", "percent": 78}]
        (side.path / "claude-usage.jsonl").write_text(json.dumps({"message": {"usage_report": {
            "rate_limits": {"limits": limits, "extra_usage": {"is_enabled": True}}}}}), encoding="utf-8")
    def suggestion_p001(py, rs):
        for key in ("stdout", "file:probe.json"):
            if key in py:
                assert "orq.py validar" in py[key]
                for command_name in ("validar", "modelo banear"):
                    py[key] = py[key].replace("orq.py " + command_name, "orq " + command_name)
    pair.run("P-037-048-204-catalog", ["comprobar", "--catalogo", "--orquestador", "codex",
             "--capacidad", "{dir}/probe.json"], transform=suggestion_p001, expected_code=0)
    for provider in ("claude", "codex", "kimi", "antigravity"):
        pair.run("P-062-079-quota-" + provider, ["cuota", "--proveedor", provider, "--capacidad", "{dir}/quota.json"],
                 expected_code=0)
        if provider != "claude":
            pair.run("P-081-082-catalog-" + provider, ["modelos", "--proveedor", provider], expected_code=0)
        args = command(provider) + ["--brief-ref", os.path.join("{dir}", "brief"), "--add-dir", "{dir}"]
        pair.run(ARGV_ROWS[provider] + "-argv-" + provider, args, transform=expected_command(suite, provider),
                 expected_code=0)
    for side in pair.sides:
        config = read_json(side.path / "providers.json")
        config["proveedores"][2]["habilitado"] = False
        (side.path / "providers.json").write_text(pretty(config), encoding="utf-8")
        (side.path / "claude-usage.jsonl").write_bytes(b"{}\n")
    pair.run("P-038-disabled", ["comprobar"], expected_code=0)
    pair.run("P-065-077-unknown-claude", ["cuota", "--proveedor", "claude", "--capacidad", "{dir}/quota.json"],
             expected_code=0)
    empty = Pair(suite, "no-catalog")
    empty.run("P-084-missing-catalog", ["modelos", "--proveedor", "codex"], expected_code=2)
    empty.run("P-040-043-catalog-errors", ["comprobar", "--catalogo"], expected_code=0)
    empty.run("P-069-kimi-not-in-path", ["cuota", "--proveedor", "kimi"], expected_code=2)
    agent_only = Pair(suite, "agent-only")
    for side in agent_only.sides:
        config = read_json(side.path / "providers.json")
        claude = config["proveedores"][0]
        claude["integraciones"] = [entry for entry in claude["integraciones"] if entry["adaptador"] == "claude-agent"]
        (side.path / "providers.json").write_text(pretty(config), encoding="utf-8")
    agent_only.run("P-059-no-automatic-quota", ["cuota", "--proveedor", "claude"], expected_code=1)
    agent_only.run("P-088-no-usable-integration", command("claude") + ["--orquestador", "codex"], expected_code=2)


def simulated(suite):
    pair = Pair(suite, "simulation", "selection")
    pair.fake_path()
    for side in pair.sides:
        side.env["ORQUESTADOR_SIMULADO"] = "1"
        side.env["ORQ_SIMULATED_BIN"] = str(suite.bin_dir / ("simulado" + SUFFIX))
    pair.run("P-042-simulation", ["comprobar"], expected_code=0)
    pair.run("P-074-default-quota", ["cuota", "--proveedor", "sim"], expected_code=0)
    for side in pair.sides:
        fixture = side.path / "sim-quota.json"
        fixture.write_text(pretty({"proveedor": "sim", "fuente": "manual", "hora": "2099-01-01T00:00:00+00:00",
                                   "medidores": [], "avisos": ["fixture"]}), encoding="utf-8")
        side.env["ORQUESTADOR_SIMULADO_CUOTA"] = str(fixture)
    pair.run("P-074-fixture", ["cuota", "--proveedor", "sim"], expected_code=0)
    args = command("sim") + ["--salida", "{dir}/report"]
    pair.run("P-098-fake-executable", args, transform=expected_command(suite, "sim"), expected_code=0)
    for side in pair.sides:
        del side.env["ORQUESTADOR_SIMULADO"]
    pair.run("P-098-guard", args, expected_code=2)


def simulated_report_newline_p098(py):
    report = py["file:out.md"]
    assert "\n" not in report.replace("\r\n", "")
    py["file:out.md"] = report.replace("\r\n", "\n")


def hosted(pair):
    for side in pair.sides:
        path = side.path / "data/runs" / RUN
        path.mkdir(parents=True)
        side.env.update(ORQ_APP_RUN_DIR=str(path), ORQ_APP_RUN_ID=RUN)


def assignment(pair):
    seed = read_json(TESTS / "selection/historico.json")
    for kind, data in seed[:3]:
        register(pair, pair.sides[0].path.parent.name + "-setup-" + kind, kind, data, expected_code=0)


def hosted_plan(suite):
    pair = Pair(suite, "hosted-plan")
    hosted(pair)
    def validate(py, rs):
        raw = rs.pop("file:data/runs/" + RUN + "/plan.json")
        data = json.loads(raw)
        assert datetime.fromisoformat(data.pop("validatedAt")).utcoffset().total_seconds() == 0
        assert data == {"tasks": [{"id": "T", "phase": "pistas", "files": ["src/a"]}]}
    plan = {"tareas": [{"id": "T", "fase": "pistas", "archivos": ["src/a"]}]}
    pair.run("P-181-183-hosted-plan", ["validar-plan", "-"], pretty(plan), transform=validate, expected_code=0)
    for side in pair.sides:
        path = side.path / "data/runs" / RUN / "plan.json"
        path.unlink(missing_ok=True)
        path.mkdir()
    def warning(py, rs):
        assert rs["stderr"].startswith("aviso: no se pudo escribir la instantánea del plan ")
        assert len(rs["stderr"].splitlines()) == 1
        assert py["stderr"] == ""
        rs["stderr"] = ""
    pair.run("P-181-183-hosted-warning", ["validar-plan", "-"], pretty(plan), transform=warning, expected_code=0)


def launch(suite, provider, variant="success"):
    pair = Pair(suite, f"launch-{provider}-{variant}")
    pair.fake_path()
    if provider == "claude":
        for side in pair.sides:
            bindir = side.path / "empty"
            shutil.copy2(suite.bin_dir / ("codex" + SUFFIX), bindir / ("claude" + SUFFIX))
            side.env["PATH"] = str(bindir)
    if variant == "hosted":
        hosted(pair)
        assignment(pair)
        for side in pair.sides:
            with closing(sqlite3.connect(side.path / "history.sqlite3")) as db:
                db.execute("UPDATE asignaciones SET metricas='{}', evidencias='[]'")
                db.commit()
    if provider == "sim":
        for side in pair.sides:
            shutil.copyfile(TESTS / "selection/proveedores.json", side.path / "providers.json")
            side.env.update(ORQUESTADOR_SIMULADO="1", ORQ_SIMULATED_BIN=str(suite.bin_dir / ("simulado" + SUFFIX)))
    for side in pair.sides:
        (side.path / "a.md").write_text("Encargo ñ", encoding="utf-8")
        brief = {"failure": "FALLO", "timeout": "DORMIR", "cancel": "DORMIR"}.get(variant, "Informe")
        (side.path / "b.md").write_text(brief, encoding="utf-8")
        if provider == "kimi":
            path = side.path / "kimi-home/sessions/example/kimi-demo/agents/main"
            path.mkdir(parents=True)
            wire = TESTS.parent.parent / "orq-engine/src/providers/kimi/fixtures/wire.jsonl"
            shutil.copyfile(wire, path / "wire.jsonl")
    args = command(provider, "lanzar")
    for flag, file in (("--brief", "a.md"), ("--brief", "b.md"), ("--salida", "out.md"), ("--meta", "meta.json")):
        args += [flag, os.path.join("{dir}", file)]
    if variant == "timeout":
        args += ["--timeout", "1"]
    if variant == "hosted":
        args += ["--asignacion", "1"]
    def compare(py, rs):
        base = json.loads(py["stdout"])
        expected_state = {"failure": "fallido", "timeout": "timeout", "cancel": "cancelado"}.get(variant, "terminado")
        assert base["estado"] == ("fallido" if provider == "antigravity" else expected_state)
        for obj in (py, rs):
            if obj["code"] not in (0, 1) or not obj["stdout"]:
                continue
            doc = json.loads(obj["stdout"])
            assert obj["stdout"] == pretty(doc) + "\n"
            assert obj["file:meta.json"] == pretty(doc).replace("\n", os.linesep)
            if variant == "hosted":
                key = "file:history.sqlite3"
                db = json.loads(obj[key])
                fields = [col[1] for col in db["asignaciones/columns"]]
                row, = db["asignaciones/rows"]
                for field, role in (("pid", "P-113"), ("duracion_s", "P-121")):
                    pos = fields.index(field)
                    assert row[pos] == doc[field]
                    row[pos] = role
                assert doc["asignacion_id"] == 1
                if obj is py:
                    for field, preserved in (("metricas", "{}"), ("evidencias", "[]")):
                        pos = fields.index(field)
                        assert row[pos] is None
                        row[pos] = preserved
                obj[key] = pretty(db)
            if variant == "hosted" and obj is rs:
                records = [k for k in rs if k.startswith("file:data/runs/" + RUN + "/workers/")]
                assert len(records) == 1, (rs.keys(), rs["stderr"])
                handoff_key, = records
                handoff = json.loads(rs.pop(handoff_key))
                assert UUID(handoff["launchId"]).version == 4 and handoff_key.endswith(handoff["launchId"] + ".json")
                assert handoff["state"] == "completed" and handoff["sessionId"] == SESSION
                assert handoff["assignmentId"] == 1 and handoff["taskId"] == "H1"
                assert handoff["provider"] == provider and handoff["pid"] == doc["pid"]
                assert handoff["exitCode"] == doc["codigo_salida"] and handoff["endedAt"]
            assert type(doc["pid"]) is int and doc["pid"] > 0
            assert type(doc["duracion_s"]) is float and 0 <= doc["duracion_s"] < 15
            doc["pid"], doc["duracion_s"] = "<P-112-pid>", "<P-116-duration>"
            if obj is py:
                projected_argv(suite, provider, doc["argv"])
                if provider in ("codex", "claude") and variant not in ("timeout", "cancel"):
                    tail = {key: doc.pop(key) for key in ("asignacion_id",) if key in doc}
                    doc.update(metadatos={"sesion": SESSION}, **tail)
                if provider == "sim":
                    simulated_report_newline_p098(obj)
            if obj is rs and provider in ("kimi", "antigravity"):
                flag = "--agent-file" if provider == "kimi" else "--settings"
                resource = Path(doc["argv"][doc["argv"].index(flag) + 1])
                key = "file:" + resource.relative_to("{dir}").as_posix()
                expected = suite.script.parents[1] / "plantillas" / resource.name
                py[key] = expected.read_bytes().decode("utf-8")
            obj["stdout"] = pretty(doc) + "\n"
            obj["file:meta.json"] = pretty(doc).replace("\n", os.linesep)
    pair.run(f"P-105-128-{provider}-{variant}", args, transform=compare, cancel=variant == "cancel",
             expected_code=int(variant in ("failure", "timeout", "cancel") or provider == "antigravity"))

