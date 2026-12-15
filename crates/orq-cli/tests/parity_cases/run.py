import json
import stat
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import HERE, TESTS, Pair, Suite, read_json
from differences import global_cases, record_cases, review_author_exclusion
from deadlines import deadline
from edge_cases import (config_edges, configuration_overrides, default_routes, existing_database, lifecycle,
                        selection_edges, selection_overrides, windows_shim)
from providers import launch, probes, simulated


def copied_oracle(value):
    skill = Path(value).resolve(strict=True)
    for home in (".claude", ".agents", ".codex"):
        if skill.is_relative_to((Path.home() / home / "skills").resolve()):
            raise ValueError("ORQ_PYTHON_SKILL_DIR must point to a read-only copy")
    script = skill / "scripts/orq.py"
    required = [script, skill / "politica.json", skill / "proveedores.json",
                *script.parent.glob("*.py"), skill / "scripts/tests/trabajador_simulado.py"]
    for path in required:
        if not path.resolve(strict=True).is_relative_to(skill) or path.stat().st_mode & stat.S_IWUSR:
            raise ValueError(f"Expected a read-only oracle file inside the copy: {path}")
    return script


def imported(suite, group):
    pair = Pair(suite, group, group)
    if group == "selection":
        for i, (kind, data) in enumerate(read_json(TESTS / group / "historico.json")):
            pair.run(f"A14-seed-{i}-{kind}", ["registrar", kind, "--datos", "-"],
                     json.dumps(data), expected_code=0)
    codes = {entry["nombre"]: entry["codigo"] for entry in read_json(TESTS / group / "python.json")}
    for case in read_json(TESTS / group / "casos.json"):
        name = group + "/" + case["nombre"]
        if "antes" in case:
            pair.run(name + "/setup", case["antes"], expected_code=0)
        transform = review_author_exclusion if name == "selection/seleccionar_revision_independiente" else None
        pair.run(name, case["args"], case.get("stdin", ""), transform=transform,
                 expected_code=codes[case["nombre"]])


def main():
    script = copied_oracle(sys.argv[1])
    binary = Path(sys.argv[2]).resolve(strict=True)
    suite = Suite(Path(sys.argv[3]), script, binary)
    suite.version = sys.argv[4]
    suite.build_fakes()
    with ThreadPoolExecutor(max_workers=4) as pool:
        jobs = [pool.submit(deadline, suite, provider, action) for provider, action in (
            ("codex", "cuota"), ("codex", "modelos"), ("claude", "cuota"), ("antigravity", "cuota"))]
        standard_cases(suite)
        for job in jobs:
            job.result()
    suite.finish()


def standard_cases(suite):
    config_edges(suite)
    default_routes(suite)
    existing_database(suite)
    lifecycle(suite)
    selection_edges(suite)
    selection_overrides(suite)
    configuration_overrides(suite)
    windows_shim(suite)
    probes(suite)
    simulated(suite)
    for provider, variant in (("codex", "assignment"), ("codex", "failure"), ("codex", "timeout"),
                              ("codex", "cancel"), ("kimi", "success"), ("claude", "success"),
                              ("antigravity", "failure"), ("sim", "success")):
        launch(suite, provider, variant)
    global_cases(suite)
    record_cases(suite)
    for group in ("commands", "selection"):
        imported(suite, group)


if __name__ == "__main__":
    main()

