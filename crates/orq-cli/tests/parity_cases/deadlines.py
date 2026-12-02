import json
import shutil

from harness import Pair, SUFFIX, pretty


def deadline(suite, provider, action):
    pair = Pair(suite, f"deadline-{provider}-{action}")
    for side in pair.sides:
        fake = ("agy" if provider == "antigravity" else provider) + SUFFIX
        shutil.copy2(suite.bin_dir / ("codex" + SUFFIX), side.path / "empty" / fake)
        side.env["PARITY_QUOTA_DEADLINE"] = "1"

    def adr_0012_p192_p193(py, rs):
        assert py.pop("stdout") == "" and py.pop("code") == 1
        error = py.pop("stderr")
        assert "Traceback" in error and ("queue.Empty" if provider == "codex" else "TimeoutExpired") in error
        if action == "modelos":
            assert rs.pop("code") == 2 and rs.pop("stdout") == ""
            assert rs.pop("stderr") == "error: app-server sin respuesta a model/list\n"
            return
        assert rs.pop("code") == 0 and rs.pop("stderr") == ""
        raw = rs.pop("stdout")
        obj = json.loads(raw)
        assert raw == pretty(obj) + "\n"
        assert set(obj) == {"lectura", "presupuestos", "avisos"}
        snap = obj["lectura"]
        sources = {"claude": "claude-usage", "codex": "codex-app-server", "antigravity": "antigravity-usage"}
        assert (snap["proveedor"], snap["fuente"], snap["hora"], snap["medidores"]) == (
            provider, sources[provider], "<utc>", [])
        warning, = snap["avisos"]
        assert "desconocida" in warning and ("sin respuesta" if provider == "codex" else "/usage") in warning
        assert obj["presupuestos"] and all(entry["restante_pct"] is None and entry["ventanas"] == []
                                            for entry in obj["presupuestos"].values())

    pair.run(f"P-192-193-{provider}-{action}", [action, "--proveedor", provider],
             transform=adr_0012_p192_p193, expected_code=1, timeout=75)

