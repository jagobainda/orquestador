import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";

import { expect, test } from "@playwright/test";

import { binaries, repoRoot } from "../../fixtures/app";
import {
  createSandbox,
  runOrq,
  seedConfiguration,
  type Sandbox,
} from "../../fixtures/hosted";

const CONFIRMATION =
  "la familia gpt-astra requiere confirmación del usuario en cada lanzamiento";
const UNTESTED = "sim/c no está autorizado ni probado";

interface Candidate {
  ref: string;
  excluido: string | null;
}

function addNightModels(dataDir: string): void {
  const file = join(dataDir, "proveedores.json");
  const providers = JSON.parse(readFileSync(file, "utf8"));
  const simulated = providers.proveedores.find(
    (provider: { id: string }) => provider.id === "sim",
  );
  const [base] = simulated.modelos;
  simulated.modelos.push(
    { ...base, id: "b", familia: "gpt-astra" },
    { ...base, id: "c", familia: "c" },
  );
  writeFileSync(file, JSON.stringify(providers, null, 2));
}

function rejected(sandbox: Sandbox, args: string[]): string {
  const result = spawnSync(binaries.orq, args, {
    env: sandbox.environment,
    encoding: "utf8",
  });
  expect(result.status, result.stderr).toBe(2);
  expect(result.stdout).toBe("");
  return result.stderr;
}

test("night mode: a scheduled check and an unattended execution only launch authorized models without confirmation", () => {
  const sandbox = createSandbox();
  try {
    seedConfiguration(sandbox.dataDir);
    addNightModels(sandbox.dataDir);
    const orq = (...args: string[]) => runOrq(sandbox, args);
    const scratch = join(dirname(sandbox.dataDir), "scratch");
    mkdirSync(scratch);
    const capacity = join(scratch, "capacidad.json");
    const nightError = (reason: string) =>
      `error: la ejecución E1 está en modo noche: ${reason}\n`;

    const far = new Date(Date.now() + 12 * 3_600_000);
    const clock = [far.getHours(), far.getMinutes()]
      .map((part) => String(part).padStart(2, "0"))
      .join(":");
    const schedule = orq("esperar", "--hasta", clock, "--comprobar") as {
      esperado_s: number;
    };
    expect(Object.keys(schedule)).toEqual([
      "hasta",
      "hasta_local",
      "esperado_s",
    ]);
    expect(schedule.esperado_s).toBeGreaterThan(0);
    expect(schedule.esperado_s).toBeLessThanOrEqual(90_000);

    orq("capacidad", "--orquestador", "sim/a", "--capacidad", capacity);
    orq(
      "cuota",
      "--presupuesto",
      "sim-plan",
      "--restante",
      "80",
      "--fuente",
      "panel",
      "--capacidad",
      capacity,
    );
    orq("modelo", "autorizar", "--proveedor", "sim", "--modelo", "a");
    orq(
      "registrar",
      "ejecucion",
      "--datos",
      JSON.stringify({
        id: "E1",
        orquestador_proveedor: "sim",
        orquestador_modelo: "a",
        scratchpad: scratch,
        modo: "noche",
      }),
    );
    const task = join(scratch, "T1.json");
    writeFileSync(
      task,
      JSON.stringify({
        id: "T1",
        rol: "implementacion",
        categorias: ["implementacion"],
        complejidad: 2,
        criticidad: "media",
        verificable: true,
        reversible: true,
      }),
    );
    const selection = orq(
      "seleccionar",
      "--tarea",
      task,
      "--capacidad",
      capacity,
      "--ejecucion",
      "E1",
      "--registrar",
    ) as {
      modo: string;
      elegido: { modelo: string; esfuerzo: string; adaptador: string };
      requiere_autorizacion_usuario: boolean;
      candidatos: Candidate[];
    };
    expect(selection.modo).toBe("noche");
    expect(selection.elegido.modelo).toBe("a");
    expect(selection.requiere_autorizacion_usuario).toBe(false);
    const exclusion = (reference: string) =>
      selection.candidatos.find((candidate) => candidate.ref === reference)
        ?.excluido;
    expect(exclusion("sim/b")).toBe(`modo noche: ${CONFIRMATION}`);
    expect(exclusion("sim/c")).toBe(`modo noche: ${UNTESTED}`);

    const assignment = (modelo: string) =>
      JSON.stringify({
        ejecucion_id: "E1",
        tarea_id: "T1",
        proveedor: "sim",
        modelo,
        esfuerzo: selection.elegido.esfuerzo,
        adaptador: selection.elegido.adaptador,
      });
    expect(
      rejected(sandbox, [
        "registrar",
        "asignacion",
        "--datos",
        assignment("b"),
      ]),
    ).toBe(nightError(CONFIRMATION));
    const record = () =>
      String(
        (
          orq("registrar", "asignacion", "--datos", assignment("a")) as {
            asignacion_id: number;
          }
        ).asignacion_id,
      );

    const brief = join(scratch, "T1.md");
    writeFileSync(brief, "Encargo T1\nSALIDA=0");
    const report = join(scratch, "informes", "T1.md");
    const meta = join(scratch, "lanzamiento", "T1.meta.json");
    const launch = (verb: string, modelo: string, asignacion: string) => [
      verb,
      "--proveedor",
      "sim",
      "--modelo",
      modelo,
      "--rol",
      "implementacion",
      "--repo",
      sandbox.projectDir,
      "--salida",
      report,
      ...(verb === "lanzar" ? ["--brief", brief, "--meta", meta] : []),
      "--asignacion",
      asignacion,
    ];

    const first = record();
    expect(rejected(sandbox, launch("comando", "c", first))).toBe(
      nightError(UNTESTED),
    );
    expect(rejected(sandbox, launch("lanzar", "b", first))).toBe(
      nightError(CONFIRMATION),
    );
    expect(existsSync(meta)).toBe(false);
    expect(existsSync(report)).toBe(false);

    expect(orq(...launch("lanzar", "a", record()))).toMatchObject({
      estado: "terminado",
      codigo_salida: 0,
    });
    expect(readFileSync(report, "utf8")).toContain("Encargo T1");
  } finally {
    sandbox.remove();
  }
});

test("night mode: an Astra authorization assigns and launches only the covered task", async () => {
  const { parsePrompt, launchArgv } = await import(
    pathToFileURL(
      join(repoRoot, "claude-plugin", "orquestador", "hooks", "launch.ts"),
    ).href
  );
  const sandbox = createSandbox();
  try {
    seedConfiguration(sandbox.dataDir);
    const root = dirname(sandbox.dataDir);
    const fakeBin = join(root, "bin");
    mkdirSync(fakeBin);
    const fakeCodex = join(
      fakeBin,
      process.platform === "win32" ? "codex.exe" : "codex",
    );
    copyFileSync(process.execPath, fakeCodex);
    chmodSync(fakeCodex, 0o755);
    sandbox.environment.PATH = fakeBin;
    writeFileSync(
      join(sandbox.projectDir, "exec"),
      `const { readFileSync } = require("node:fs");
const args = process.argv.slice(2);
const model = args[args.indexOf("-m") + 1];
const text = model + ": " + readFileSync(0, "utf8");
console.log(JSON.stringify({ type: "item.completed", item: { type: "agent_message", text } }));
`,
    );

    const installedPolicy = join(sandbox.dataDir, "politica.json");
    const policy = JSON.parse(readFileSync(installedPolicy, "utf8"));
    policy.familias_confirmacion_lanzamiento = [];
    const alternatePolicy = join(root, "otra politica.json");
    writeFileSync(alternatePolicy, JSON.stringify(policy));
    const model = "gpt-6.2-astra";
    const orq = (...args: string[]) => runOrq(sandbox, args);
    orq("modelo", "autorizar", "--proveedor", "codex", "--modelo", model);
    orq(
      "registrar",
      "ejecucion",
      "--datos",
      JSON.stringify({
        id: "E2",
        orquestador_proveedor: "claude",
        orquestador_modelo: "claude-opus-5-5",
        modo: "noche",
        autorizaciones: [{ familia: "gpt-astra", tareas: ["X"] }],
      }),
    );
    const capacity = join(root, "capacidad.json");
    orq(
      "cuota",
      "--presupuesto",
      "codex-suscripcion",
      "--restante",
      "80",
      "--capacidad",
      capacity,
    );
    const select = (id: string) =>
      orq(
        `--politica=${alternatePolicy}`,
        "seleccionar",
        "--tarea",
        JSON.stringify({
          id,
          rol: "implementacion",
          categorias: ["implementacion"],
          complejidad: 2,
          criticidad: "media",
        }),
        "--capacidad",
        capacity,
        "--ejecucion",
        "E2",
        "--asignar",
      ) as {
        asignacion_id: number | null;
        autorizacion_id?: number;
        elegido: { proveedor: string; modelo: string } | null;
        candidatos: Candidate[];
      };

    const selection = select("X");
    expect(selection.elegido).toMatchObject({
      proveedor: "codex",
      modelo: model,
    });
    expect(selection.asignacion_id).toEqual(expect.any(Number));
    expect(selection.autorizacion_id).toEqual(expect.any(Number));
    const header = {
      modelo: model,
      rol: "implementacion",
      repo: sandbox.projectDir,
      meta: join(root, "meta.json"),
      salida: join(root, "informe.md"),
      politica: alternatePolicy,
      asignacion: selection.asignacion_id,
    };
    const prompt = parsePrompt(`${JSON.stringify(header)}\nEncargo X`);
    if ("error" in prompt) throw new Error(prompt.error);
    const [executable, ...argv] = launchArgv(binaries.orq, "codex", prompt);
    expect(argv[0]).toBe(`--politica=${alternatePolicy}`);
    expect(argv).toContain(`--asignacion=${selection.asignacion_id}`);
    const launch = spawnSync(executable, argv, {
      env: sandbox.environment,
      cwd: header.repo,
      input: prompt.stdinBrief,
      encoding: "utf8",
    });
    expect(launch.status, launch.stderr).toBe(0);
    expect(JSON.parse(launch.stdout)).toMatchObject({
      asignacion_id: selection.asignacion_id,
      estado: "terminado",
      codigo_salida: 0,
    });
    expect(readFileSync(header.salida, "utf8")).toContain(
      `${model}: Encargo X`,
    );

    const uncovered = select("Y");
    expect(uncovered.asignacion_id).toBeNull();
    expect(uncovered.candidatos).toContainEqual({
      ref: `codex/${model}`,
      excluido: `modo noche: ${CONFIRMATION}`,
    });
    expect(orq("historial", "--ejecucion", "E2", "--json")).toMatchObject({
      asignaciones: [
        {
          id: selection.asignacion_id,
          tarea_id: "X",
          modelo: model,
          estado: "terminado",
          autorizacion_id: selection.autorizacion_id,
        },
      ],
      autorizaciones: [{ id: selection.autorizacion_id, lanzamientos: 1 }],
    });
  } finally {
    sandbox.remove();
  }
});
