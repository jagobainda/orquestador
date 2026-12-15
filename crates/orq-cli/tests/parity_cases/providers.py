import json
import os
import shutil
import sqlite3
import sys
from contextlib import closing
from pathlib import Path

from harness import HERE, SUFFIX, TESTS, Pair, pretty, read_json
from differences import register


ARGV_ROWS = {"claude": "P-094", "codex": "P-095-194", "kimi": "P-096-020", "antigravity": "P-097-020"}
MODELS = {"claude": "opus", "codex": "gpt-6.1-sol", "kimi": "kimi-code/k3.1-pro",
          "antigravity": "gemini-4-neon", "sim": "a"}
SESSION = "22222222-2222-4222-8222-222222222222"
REPORT_ORIGIN = "último mensaje del trabajador"


def command(provider, action="comando"):
    return [action, "--proveedor", provider, "--modelo", MODELS[provider], "--rol", "implementacion",
            "--repo", "{dir}"]


def projected_skill_dirs():
    home = Path.home()
    return [str(home / root / "skills") for root in (".claude", ".agents")
            if (home / root / "skills").is_dir()]


def projected_add_dirs(argv, drop=()):
    kept = []
    extra = []
    skip = False
    drop_keys = {os.path.normcase(os.path.normpath(item)) for item in drop}
    for index, token in enumerate(argv):
        if skip:
            skip = False
            continue
        if token == "--add-dir" and index + 1 < len(argv):
            directory = argv[index + 1]
            if os.path.normcase(os.path.normpath(directory)) not in drop_keys:
                extra.append(directory)
            skip = True
        else:
            kept.append(token)
    seen = set()
    for directory in [*projected_skill_dirs(), *extra]:
        key = os.path.normcase(os.path.normpath(directory))
        if key not in seen:
            seen.add(key)
            kept.extend(["--add-dir", directory])
    argv[:] = kept


def projected_argv(suite, provider, argv):
    if provider == "codex":
        assert argv[1] == "exec"
        argv.insert(2, "--json")
        if "-o" in argv:
            output = argv.index("-o")
            del argv[output:output + 2]
        argv.insert(argv.index("-C"), "--skip-git-repo-check")
    elif provider == "claude":
        k = argv.index("--output-format") + 1
        assert argv[k] == "json"
        argv[k:k+1] = ["stream-json", "--verbose"]
    elif provider in ("kimi", "antigravity"):
        k = argv.index("--agent-file" if provider == "kimi" else "--settings") + 1
        original = Path(argv[k])
        assert original.parent == suite.script.parents[1] / "plantillas"
        argv[k] = str(Path("{dir}") / "data/resources" / suite.version / provider / original.name)
        drop = (str(Path.home() / ".claude" / "skills"),) if provider == "antigravity" else ()
        projected_add_dirs(argv, drop=drop)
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


def catalog_notice(model, kind, message):
    return {"tipo": kind, "modelo": model, "mensaje": f"{model} {message}"}


def with_quota_notices(provider, *budgets):
    def compare(py, rs):
        raw = py["stdout"]
        quota = json.loads(raw)
        assert raw == pretty(quota) + "\n"
        for budget, matcher in budgets:
            observation = quota["presupuestos"][budget]
            assert observation["restante_pct"] is None and observation["ventanas"] == []
            quota["avisos"].append(
                f"{provider}: el presupuesto {budget} no coincide con ningún medidor de esta lectura ({matcher}): "
                "restante desconocido; el grupo puede no existir en el plan de la cuenta o el modelo puede haber cambiado de id")
        py["stdout"] = pretty(quota) + "\n"
    return compare


def probes(suite):
    pair = Pair(suite, "protocols")
    pair.fake_path()
    for side in pair.sides:
        side.env["ORQ_A13_RESPUESTAS"] = str(side.path)
        limits = [{"kind": "five_hour", "percent": 19}, {"kind": "opus", "scope": "opus", "percent": 78}]
        (side.path / "claude-usage.jsonl").write_text(json.dumps({"message": {"usage_report": {
            "rate_limits": {"limits": limits, "extra_usage": {"is_enabled": True}}}}}), encoding="utf-8")
    def catalog_p037_048(py, rs):
        for key in ("stdout", "file:probe.json"):
            if key in py:
                assert "orq.py validar" in py[key]
                for command_name in ("validar", "modelo banear"):
                    py[key] = py[key].replace("orq.py " + command_name, "orq " + command_name)
        raw = py["stdout"]
        check = json.loads(raw)
        assert raw == pretty(check) + "\n"
        absent = ("está habilitado en proveedores.json, pero el catálogo de esta sesión no lo ofrece: "
                  "la selección lo excluye como no disponible")
        missing_antigravity = ("gemini-4-argon", "gemini-4-hydrogen", "gemini-3.8-flash",
                               "claude-opus-5-5", "claude-sonnet-5-5")
        codex = check["codex"]
        versions = codex.pop("versiones_nuevas")
        codex["avisos_catalogo"] = [catalog_notice("gpt-6-luna", "configurado_ausente", absent),
                                   catalog_notice("gpt-6.2-sol", "catalogo_sin_configurar",
                                                  "figura en el catálogo, pero no está en proveedores.json")]
        codex["versiones_nuevas"] = versions
        check["antigravity"]["avisos_catalogo"] = [catalog_notice(model, "configurado_ausente", absent)
                                                   for model in missing_antigravity]
        py["stdout"] = pretty(check) + "\n"
    pair.run("P-037-048-204-catalog", ["comprobar", "--catalogo", "--orquestador", "codex",
             "--capacidad", "{dir}/probe.json"], transform=catalog_p037_048, expected_code=0)
    antigravity_notices = with_quota_notices("antigravity", ("antigravity-argon", "limit_id gemini-4-argon"),
                                           ("antigravity-3p", "limit_id claude-and-gpt-models"))
    for provider in ("claude", "codex", "kimi", "antigravity"):
        pair.run("P-062-079-quota-" + provider, ["cuota", "--proveedor", provider, "--capacidad", "{dir}/quota.json"],
                 transform=antigravity_notices if provider == "antigravity" else None, expected_code=0)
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
    def unknown_claude_quota(py, rs):
        stale = "claude: medidor opus (scope/limit opus) sin presupuesto en proveedores.json: 22 % restante"
        for key in ("stdout", "file:quota.json"):
            payload = json.loads(py[key])
            assert stale in payload["avisos"]
            payload["avisos"] = [warning for warning in payload["avisos"] if warning != stale]
            if key == "stdout":
                py[key] = pretty(payload) + "\n"
            else:
                py[key] = pretty(payload).replace("\n", os.linesep)
        with_quota_notices("claude", ("claude-suscripcion", "scope null"))(py, rs)
    pair.run("P-065-077-unknown-claude", ["cuota", "--proveedor", "claude", "--capacidad", "{dir}/quota.json"],
             transform=unknown_claude_quota, expected_code=0)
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


def text_mode_report(obj):
    report = obj["file:out.md"]
    assert "\n" not in report.replace("\r\n", "")
    obj["file:out.md"] = report.replace("\r\n", "\n")


def assignment(pair):
    seed = read_json(TESTS / "selection/historico.json")
    for kind, data in seed[:3]:
        register(pair, pair.sides[0].path.parent.name + "-setup-" + kind, kind, data, expected_code=0)


def launch(suite, provider, variant="success"):
    pair = Pair(suite, f"launch-{provider}-{variant}")
    pair.fake_path()
    if provider == "claude":
        for side in pair.sides:
            bindir = side.path / "empty"
            shutil.copy2(suite.bin_dir / ("codex" + SUFFIX), bindir / ("claude" + SUFFIX))
            side.env["PATH"] = str(bindir)
    if variant == "assignment":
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
    if variant == "assignment":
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
            if variant == "assignment":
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
            assert type(doc["pid"]) is int and doc["pid"] > 0
            assert type(doc["duracion_s"]) is float and 0 <= doc["duracion_s"] < 15
            doc["pid"], doc["duracion_s"] = "<P-112-pid>", "<P-116-duration>"
            if obj is py:
                projected_argv(suite, provider, doc["argv"])
                if provider in ("codex", "claude") and variant not in ("timeout", "cancel"):
                    tail = {key: doc.pop(key) for key in ("asignacion_id",) if key in doc}
                    if provider == "codex":
                        tail = {"salida_origen": REPORT_ORIGIN, **tail}
                    doc.update(metadatos={"sesion": SESSION}, **tail)
                if provider == "antigravity":
                    items = list(doc.items())
                    items.insert(list(doc).index("causa_fallo") + 1, ("detalle_error", doc["metadatos"]["error"]))
                    doc = dict(items)
                if provider == "kimi" and variant == "success":
                    assert doc["metadatos"]["tokens"] == {"entrada": 12, "salida": 5}
                    doc["metadatos"]["tokens"] = {"entrada": 12, "salida": 5, "cache_leida": 0, "total": 17}
                if variant == "cancel":
                    assert "causa_fallo" not in doc
                    doc["causa_fallo"] = "infraestructura"
                if provider == "sim":
                    text_mode_report(obj)
            if obj is rs and provider == "codex" and "file:out.md" in obj:
                text_mode_report(obj)
            if obj is rs and provider in ("kimi", "antigravity"):
                flag = "--agent-file" if provider == "kimi" else "--settings"
                resource = Path(doc["argv"][doc["argv"].index(flag) + 1])
                key = "file:" + resource.relative_to("{dir}").as_posix()
                expected = suite.script.parents[1] / "plantillas" / resource.name
                py[key] = expected.read_bytes().decode("utf-8").replace("\r\n", "\n")
            obj["stdout"] = pretty(doc) + "\n"
            obj["file:meta.json"] = pretty(doc).replace("\n", os.linesep)
    pair.run(f"P-105-128-{provider}-{variant}", args, transform=compare, cancel=variant == "cancel",
             expected_code=int(variant in ("failure", "timeout", "cancel") or provider == "antigravity"))

