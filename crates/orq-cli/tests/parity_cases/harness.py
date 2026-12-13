import difflib
import hashlib
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from contextlib import closing
from datetime import datetime
from pathlib import Path


HERE = Path(__file__).resolve().parent
TESTS = HERE.parent
START = int(time.time()) - 1
CLOCK_P025 = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\+00:00")
SUFFIX = ".exe" if os.name == "nt" else ""
SIDECARS = ("-wal", "-shm")


def read_json(path):
    return json.loads(path.read_bytes())


def pretty(obj):
    return json.dumps(obj, ensure_ascii=False, indent=2)


def dynamic_clock(match):
    stamp = match.group()
    instant = datetime.fromisoformat(stamp).timestamp()
    return "<utc>" if START <= instant <= time.time() + 1 else stamp


def history(path, scratch):
    result = {}
    with tempfile.TemporaryDirectory(dir=scratch) as temp:
        copy = Path(temp) / path.name
        for suffix in ("", "-wal"):
            if Path(str(path) + suffix).exists():
                shutil.copyfile(str(path) + suffix, str(copy) + suffix)
        with closing(sqlite3.connect(copy)) as db:
            for pragma in ("user_version", "journal_mode", "foreign_key_check", "integrity_check"):
                result[pragma] = db.execute("PRAGMA " + pragma).fetchall()
            tables = db.execute("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name").fetchall()
            for (table,) in tables:
                quoted = '"' + table.replace('"', '""') + '"'
                result[table + "/columns"] = db.execute("PRAGMA table_info(" + quoted + ")").fetchall()
                result[table + "/rows"] = db.execute("SELECT * FROM " + quoted + " ORDER BY rowid").fetchall()
    return pretty(result)


class Side:
    def __init__(self, path, command, group, bin_dir):
        self.path = path
        path.mkdir()
        (path / "empty").mkdir()
        (path / "temp").mkdir()
        self.command = command
        self.bin_dir = bin_dir
        self.env = {k: os.environ[k] for k in ("SYSTEMROOT", "WINDIR", "COMSPEC", "USERPROFILE", "HOME")
                    if k in os.environ}
        for key, subdir in {
            "ORQ_DATA_DIR": "data", "ORQUESTADOR_HISTORICO": "unused.sqlite3", "LOCALAPPDATA": "local",
            "APPDATA": "roaming", "XDG_DATA_HOME": "xdg",
            "CODEX_HOME": "codex-home", "CLAUDE_CONFIG_DIR": "claude-home", "KIMI_CODE_HOME": "kimi-home",
            "TEMP": "temp", "TMP": "temp", "TMPDIR": "temp",
        }.items():
            self.env[key] = str(path / subdir)
        self.env.update(PATH=str(path / "empty"), PATHEXT=".exe;.cmd;.bat", PYTHONUTF8="1",
                        PYTHONIOENCODING="utf-8", PYTHONDONTWRITEBYTECODE="1", NO_PROXY="*",
                        PARITY_PYTHON=sys.executable, PARITY_PROTOCOL=str(HERE / "protocol.py"))
        shutil.copyfile(TESTS / group / "proveedores.json", path / "providers.json")
        for source, dest in (("politica.json", "policy.json"), ("capacidad.json", "capacity.json")):
            shutil.copyfile(TESTS / "selection" / source, path / dest)

    def normalize_root_clock_p025(self, text):
        root = str(self.path)
        text = text.replace(json.dumps(root)[1:-1], "{dir}").replace(root, "{dir}")
        return CLOCK_P025.sub(dynamic_clock, text)

    def files(self):
        values = {}
        for path in sorted(self.path.rglob("*")):
            if not path.is_file() or path.name.endswith(SIDECARS):
                continue
            if path.suffix == ".exe":
                data = str(path.stat().st_size) + ":" + hashlib.sha256(path.read_bytes()).hexdigest()
            elif path.suffix == ".sqlite3":
                data = history(path, self.path.parent)
            else:
                data = path.read_bytes().decode("utf-8")
            values[path.relative_to(self.path).as_posix()] = self.normalize_root_clock_p025(data)
        return values

    def sidecars(self):
        return sorted(path.relative_to(self.path).as_posix() for path in self.path.rglob("*")
                      if path.name.endswith(SIDECARS))

    def run(self, args, stdin="", timeout=15, defaults=(), cancel=False):
        overrides = {"--config": "providers.json", "--politica": "policy.json", "--db": "history.sqlite3"}
        base = [item for flag, filename in overrides.items() if flag not in defaults
                for item in (flag, self.path / filename)]
        def expand(arg):
            return arg.replace("{dir}", str(self.path)).replace("{capacidad}", str(self.path / "capacity.json"))
        command = [*self.command, *base, *map(expand, args)]
        if cancel:
            with subprocess.Popen(command, cwd=self.path, env=self.env, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as worker:
                try:
                    meta = self.path / "meta.json"
                    until = time.monotonic() + 5
                    while not meta.exists() and worker.poll() is None and time.monotonic() < until:
                        time.sleep(0.01)
                    initial = read_json(meta)
                    assert initial["estado"] == "en_curso" and initial["pid"] > 0 and worker.poll() is None
                    request = self.run(["cancelar", "--meta", str(meta)])
                    assert request == {"code": 0, "stderr": "", "stdout": pretty(
                        {"solicitado": True, "meta": str(Path("{dir}") / "meta.json")}) + "\n"}
                    stdout, stderr = worker.communicate(timeout=timeout)
                finally:
                    if worker.poll() is None:
                        worker.kill()
                        worker.wait()
                proc = subprocess.CompletedProcess(command, worker.returncode, stdout, stderr)
        else:
            proc = subprocess.run(command, cwd=self.path, env=self.env, input=stdin.encode(),
                                  capture_output=True, timeout=timeout)
        def output(data):
            if len(self.command) == 1:
                assert b"\r\n" not in data, "ADR 0012: orq stdout/stderr must use LF"
            elif os.name == "nt":
                assert b"\n" not in data.replace(b"\r\n", b""), "ADR 0012: Python text mode uses CRLF"
            return self.normalize_root_clock_p025(data.decode().replace("\r\n", "\n"))
        return {"code": proc.returncode, "stdout": output(proc.stdout), "stderr": output(proc.stderr)}


INSUFFICIENT = re.compile(r"sin evidencia suficiente \((\d+) tareas; mínimo (\S+) para criticidad (\w+)\)")


def evidence_reason(reason, candidates, reference, policy_path):
    insufficient = INSUFFICIENT.search(reason)
    if not insufficient:
        return reason
    tasks, minimum, criticality = insufficient.groups()
    candidate = next(item for item in candidates if item["ref"] == reference)
    weight = candidate["n_eff"]
    if weight < float(minimum):
        updated = (f"sin evidencia suficiente (peso efectivo {weight} < mínimo {minimum} "
                   f"para criticidad {criticality}; {tasks} tareas)")
    else:
        floor = read_json(policy_path)["seleccion"]["calidad_minima"][criticality]
        lcb = candidate["lcb"]
        assert lcb < floor
        updated = (f"evidencia no concluyente (cota inferior {lcb} < calidad mínima {floor}; "
                   f"peso efectivo {weight})")
    return reason.replace(insufficient[0], updated, 1)


def selection_evidence(py, rs, policy_path):
    if py["code"] != 0 or rs["code"] != 0 or not py["stdout"].startswith("{"):
        return
    selection = json.loads(py["stdout"])
    chosen = selection["elegido"]
    if chosen is None:
        return
    reference = f'{chosen["proveedor"]}/{chosen["modelo"]}'
    old_reason = selection["motivo"]
    reason = evidence_reason(old_reason, selection["candidatos"], reference, policy_path)
    explanation = selection["explicacion"].replace(f"Motivo: {old_reason}.", f"Motivo: {reason}.", 1)
    if selection["confianza"] == "baja":
        candidate = next(item for item in selection["candidatos"] if item["ref"] == reference)
        weight, tasks = candidate["n_eff"], candidate["tareas"]
        old = f"Confianza: baja: sin evidencia suficiente ({tasks} tareas evaluadas)."
        new = f"Confianza: baja: sin evidencia suficiente ({tasks} tareas evaluadas; peso efectivo {weight})."
        assert old in explanation
        explanation = explanation.replace(old, new, 1)
    py["stdout"] = py["stdout"].replace(pretty(old_reason), pretty(reason), 1).replace(
        pretty(selection["explicacion"]), pretty(explanation), 1)


def recorded_evidence(py, policy_path):
    key = "file:history.sqlite3"
    if not isinstance(py.get(key), str):
        return
    db = json.loads(py[key])
    column = {name: index for index, name, *_ in db.get("selecciones/columns", [])}
    changed = False
    for row in db.get("selecciones/rows", []):
        reason = row[column["motivo"]]
        reference = f'{row[column["proveedor"]]}/{row[column["modelo"]]}'
        candidates = json.loads(row[column["candidatos"]] or "[]")
        updated = evidence_reason(reason, candidates, reference, policy_path)[:600]
        changed |= updated != reason
        row[column["motivo"]] = updated
    if changed:
        py[key] = pretty(db)


class Pair:
    def __init__(self, suite, name, group="commands"):
        root = suite.root / name
        root.mkdir()
        self.suite = suite
        self.sides = (
            Side(root / "python", [sys.executable, "-B", "-s", str(suite.script)], group, suite.bin_dir),
            Side(root / "rust", [suite.binary], group, suite.bin_dir),
        )

    def fake_path(self):
        for side in self.sides:
            side.env["PATH"] = str(side.bin_dir)

    def run(self, name, args, stdin="", transform=None, expected_code=None, timeout=15, defaults=(),
            cancel=False, python_args=None):
        observed = []
        for side, side_args in zip(self.sides, (args if python_args is None else python_args, args)):
            before = side.files()
            result = side.run(side_args, stdin, timeout, defaults, cancel)
            after = side.files()
            for key in before.keys() | after.keys():
                if before.get(key) != after.get(key):
                    result["file:" + key] = after.get(key)
            observed.append(result)
        py, rs = observed
        if expected_code is not None:
            assert py["code"] == expected_code, (name, py["stderr"], py["code"])
        policy_path = self.sides[0].path / "policy.json"
        if args and args[0] == "seleccionar" and "--forzar" not in args:
            selection_evidence(py, rs, policy_path)
        recorded_evidence(py, policy_path)
        if transform:
            transform(py, rs)
        self.suite.compare(name, py, rs)
        return py, rs


class Suite:
    def __init__(self, root, script, binary):
        self.root, self.script, self.binary = root, script, binary
        self.bin_dir = root / "bin"
        self.bin_dir.mkdir()
        self.failures = {}
        self.count = 0

    def build_fakes(self):
        for source, name in ((TESTS / "commands/fake_cli.rs", "claude"), (HERE / "protocol_cli.rs", "codex"),
                             (TESTS.parents[2] / "e2e/fake-cli/src/main.rs", "simulado")):
            subprocess.run(["rustc", "--edition", "2024", "-C", "debuginfo=0", str(source),
                            "-o", str(self.bin_dir / (name + SUFFIX))], check=True, timeout=30)
        for name in ("kimi", "agy"):
            shutil.copy2(self.bin_dir / ("codex" + SUFFIX), self.bin_dir / (name + SUFFIX))

    def compare(self, name, py, rs):
        self.count += 1
        for key in sorted(py.keys() | rs.keys()):
            if py.get(key) == rs.get(key) and (key in py) == (key in rs):
                continue
            reference = f"{name}/{key}"
            assert reference not in self.failures, reference
            a, b = str(py.get(key, "<absent>")), str(rs.get(key, "<absent>"))
            self.failures[reference] = "\n".join(list(difflib.unified_diff(
                a.splitlines(), b.splitlines(), "Python", "Rust", n=1, lineterm=""))[:20])[:1800]

    def finish(self):
        pending = read_json(HERE / "pending.json")
        added = self.failures.keys() - pending.keys()
        fixed = pending.keys() - self.failures.keys()
        for key in sorted(added):
            print(key, self.failures[key], sep="\n")
        for key in sorted(fixed):
            print(f"Resolved pending case: {key}")
        print(f"{self.count} CLI comparisons; {len(self.failures)} pending observations", flush=True)
        assert not added and not fixed, "observed divergences differ from pending.json"

