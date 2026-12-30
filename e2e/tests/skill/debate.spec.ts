import { spawnSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
} from "node:fs";
import { dirname, isAbsolute, join, relative } from "node:path";
import { pathToFileURL } from "node:url";

import { expect, test } from "@playwright/test";

import { binaries, repoRoot } from "../../fixtures/app";
import {
  createSandbox,
  DEFAULTS,
  runOrq,
  seedConfiguration,
  type Sandbox,
} from "../../fixtures/hosted";

const DEBATER_PROVIDER = "kimi";
const DEBATER_MODEL = modelOfFamily(DEBATER_PROVIDER, "kimi-pro").id;
const DEBATER_REF = `${DEBATER_PROVIDER}/${DEBATER_MODEL}`;
const MIRROR_PROVIDER = "sim";
const MIRROR_REF = `${MIRROR_PROVIDER}/${DEBATER_MODEL}`;
const REVIEWER_MODEL = "a";
const LIGHT_REF = `claude/${modelOfFamily("claude", "claude-haiku").id}`;
const MODERATOR_PROVIDER = "claude";
const MODERATOR_MODEL = modelOfFamily(MODERATOR_PROVIDER, "claude-opus").id;
const MODERATOR_REF = `${MODERATOR_PROVIDER}/${MODERATOR_MODEL}`;
const EXECUTION_ID = "DEB-1";
const PRIVATE_MARKER = "correspondencia-privada-7f3a";
const COMMON_BRIEF = "Eres un participante en un debate técnico.";
const SKILL_DIR = join(repoRoot, "skill", "orquestador");

const MODEL_VERSION =
  /\b(?:(?:gpt|gemini)[\s-]+\d[\w.-]*|claude(?:[\s-]+[a-z]+)*[\s-]+\d[\w.-]*|k\d+(?:\.\d+)?(?:-pro)?|(?:opus|sonnet|haiku|fable|sol|luna|terra|astra|neon|argon|hydrogen|flash|carbon)[\s-]+\d[\w.-]*)\b/gi;

const ACTIVATION_KEYS = [
  "Debate:",
  "- Tema:",
  "- Debatientes:",
  "- Propuestas por debatiente:",
  "- Finalistas:",
  "- Especificaciones:",
  "- Prompt de implementación:",
  "- Cuota:",
  "- Rondas:",
];

interface Selection {
  elegido: { proveedor: string; modelo: string; esfuerzo: string } | null;
  asignacion_id: number | null;
  candidatos: { ref: string; excluido: string | null }[];
}

interface LaunchMeta {
  argv: string[];
  cwd: string;
  estado: string;
  codigo_salida: number | null;
  asignacion_id?: number;
}

interface ObservedProcess {
  argv: string[];
  cwd: string;
  brief: string;
}

interface CatalogModel {
  id: string;
  familia: string;
  version: string;
}

interface CatalogProvider {
  id: string;
  modelos: CatalogModel[];
}

interface HistoryEntry {
  id: number;
  tarea_id: string;
  intento: number;
  proveedor: string;
  modelo: string;
  estado: string;
  evaluaciones: string | null;
}

interface DebateTurn {
  taskId: string;
  letter: "A" | "B";
  round: "R1" | "R3" | "R6";
  perspective: string;
}

function modelOfFamily(providerId: string, family: string): CatalogModel {
  const catalog = JSON.parse(
    readFileSync(join(DEFAULTS, "proveedores.json"), "utf8"),
  ) as { proveedores: CatalogProvider[] };
  const model = catalog.proveedores
    .find(({ id }) => id === providerId)
    ?.modelos.find(({ familia }) => familia === family);
  if (!model) throw new Error(`${providerId} has no ${family} model`);
  return model;
}

function addMirrorModel(dataDir: string): void {
  const file = join(dataDir, "proveedores.json");
  const config = JSON.parse(readFileSync(file, "utf8"));
  const simulated = config.proveedores.find(
    (entry: CatalogProvider) => entry.id === MIRROR_PROVIDER,
  );
  const { id, familia, version } = modelOfFamily(DEBATER_PROVIDER, "kimi-pro");
  const [base] = simulated.modelos;
  simulated.modelos.push({ ...base, id, familia, version });
  writeFileSync(file, JSON.stringify(config, null, 2));
}

function installFakeKimi(binDir: string): void {
  mkdirSync(binDir, { recursive: true });
  const entry = join(
    binDir,
    "node_modules",
    "@moonshot-ai",
    "kimi-code",
    "dist",
    "main.mjs",
  );
  mkdirSync(dirname(entry), { recursive: true });
  writeFileSync(
    entry,
    `import { readFileSync, writeFileSync } from "node:fs";
const args = process.argv.slice(2);
const capture = process.env.FAKE_KIMI_CAPTURE;
if (capture) {
  const [, briefPath] = args[args.indexOf("-p") + 1].match(/ en (.+) y /);
  const brief = readFileSync(briefPath, "utf8");
  writeFileSync(capture, JSON.stringify({ argv: args, cwd: process.cwd(), brief }));
}
const modelIndex = args.indexOf("-m");
const model = modelIndex >= 0 ? args[modelIndex + 1] : "desconocido";
console.log(JSON.stringify({ role: "assistant", content: "Entrega simulada de " + model }));
`,
  );
  if (process.platform === "win32") {
    copyFileSync(process.execPath, join(binDir, "node.exe"));
    writeFileSync(join(binDir, "kimi.cmd"), "@echo off\r\n");
  } else {
    const launcher = join(binDir, "kimi");
    writeFileSync(
      launcher,
      `#!/bin/sh\nexec "${process.execPath}" "${entry}" "$@"\n`,
    );
    chmodSync(launcher, 0o755);
  }
}

function comparable(path: string): string {
  return process.platform === "win32" ? path.toLowerCase() : path;
}

function isSameOrAncestor(directory: string, target: string): boolean {
  const path = relative(comparable(directory), comparable(target));
  return path === "" || (!path.startsWith("..") && !isAbsolute(path));
}

function assertIsolatedLaunch(
  meta: LaunchMeta,
  observed: ObservedProcess,
  expected: {
    privateScratch: string;
    cwd: string;
    roundDir: string;
    publicDir: string;
    otherLetterDir: string;
    track: string;
  },
): void {
  expect(meta.argv.slice(1)).toEqual(observed.argv);
  expect(observed.brief).toContain(COMMON_BRIEF);
  expect(observed.brief).toContain(expected.track);
  for (const secret of [
    PRIVATE_MARKER,
    DEBATER_MODEL,
    expected.privateScratch,
    expected.otherLetterDir,
  ]) {
    expect(comparable(observed.brief)).not.toContain(comparable(secret));
  }
  for (const { argv, cwd } of [meta, observed]) {
    expect(comparable(cwd)).toBe(comparable(expected.cwd));
    for (const token of argv) {
      expect(comparable(token)).not.toContain(
        comparable(expected.privateScratch),
      );
    }
    const directories = argv.filter(
      (_, index) => argv[index - 1] === "--add-dir",
    );
    expect(directories).toEqual(
      expect.arrayContaining([expected.roundDir, expected.publicDir]),
    );
    const letterDir = dirname(expected.roundDir);
    for (const directory of [cwd, ...directories]) {
      expect(
        isSameOrAncestor(directory, expected.privateScratch),
        directory,
      ).toBe(false);
      expect(
        directory === expected.roundDir ||
          (!isSameOrAncestor(directory, letterDir) &&
            !isSameOrAncestor(letterDir, directory)),
        directory,
      ).toBe(true);
      expect(
        isSameOrAncestor(directory, expected.otherLetterDir),
        directory,
      ).toBe(false);
      expect(
        isSameOrAncestor(expected.otherLetterDir, directory),
        directory,
      ).toBe(false);
    }
  }
}

function runOrqRejected(sandbox: Sandbox, args: string[]): string {
  const result = spawnSync(binaries.orq, args, {
    env: sandbox.environment,
    encoding: "utf8",
  });
  expect(result.status, result.stderr).not.toBe(0);
  expect(result.stdout).toBe("");
  return result.stderr;
}

test("debate mode: isolates correspondence, tracks same-model debaters across rounds, and excludes author models from review", async () => {
  const { parsePrompt, launchArgv } = await import(
    pathToFileURL(
      join(repoRoot, "claude-plugin", "orquestador", "hooks", "launch.ts"),
    ).href
  );
  const sandbox = createSandbox();
  try {
    seedConfiguration(sandbox.dataDir);
    addMirrorModel(sandbox.dataDir);
    const root = dirname(sandbox.dataDir);
    const fakeBin = join(root, "bin");
    installFakeKimi(fakeBin);
    sandbox.environment.PATH = fakeBin;

    const privateScratch = join(root, "scratch-privado");
    const debateDir = join(root, "debate");
    const publicDir = join(debateDir, "publico");
    const correspondencePath = join(
      privateScratch,
      "debate",
      "correspondencia.md",
    );
    const commonBriefPath = join(publicDir, "brief-comun.md");
    mkdirSync(dirname(correspondencePath), { recursive: true });
    mkdirSync(publicDir, { recursive: true });
    writeFileSync(
      correspondencePath,
      `${PRIVATE_MARKER}\nA = ${DEBATER_REF} (minimalista)\nB = ${DEBATER_REF} (ambicioso)\n`,
    );
    writeFileSync(commonBriefPath, `${COMMON_BRIEF}\n`);

    const orq = (...args: string[]) => runOrq(sandbox, args);
    const capacity = join(privateScratch, "capacidad.json");
    orq("capacidad", "--orquestador", MODERATOR_REF, "--capacidad", capacity);
    orq(
      "cuota",
      "--presupuesto",
      "kimi-suscripcion",
      "--restante",
      "80",
      "--fuente",
      "panel",
      "--capacidad",
      capacity,
    );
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
    orq(
      "modelo",
      "autorizar",
      "--proveedor",
      DEBATER_PROVIDER,
      "--modelo",
      DEBATER_MODEL,
    );
    orq(
      "modelo",
      "autorizar",
      "--proveedor",
      MIRROR_PROVIDER,
      "--modelo",
      DEBATER_MODEL,
    );
    orq(
      "modelo",
      "autorizar",
      "--proveedor",
      MIRROR_PROVIDER,
      "--modelo",
      REVIEWER_MODEL,
    );
    orq(
      "registrar",
      "ejecucion",
      "--datos",
      JSON.stringify({
        id: EXECUTION_ID,
        orquestador_proveedor: MODERATOR_PROVIDER,
        orquestador_modelo: MODERATOR_MODEL,
        scratchpad: privateScratch,
      }),
    );

    const turns: DebateTurn[] = [
      { taskId: "R1-A", letter: "A", round: "R1", perspective: "minimalista" },
      { taskId: "R1-B", letter: "B", round: "R1", perspective: "ambicioso" },
      { taskId: "R3-A", letter: "A", round: "R3", perspective: "minimalista" },
      { taskId: "R3-B", letter: "B", round: "R3", perspective: "ambicioso" },
      {
        taskId: "R6-B",
        letter: "B",
        round: "R6",
        perspective: "ambicioso",
      },
      {
        taskId: "R6-A",
        letter: "A",
        round: "R6",
        perspective: "minimalista",
      },
    ];

    const launchesDir = join(privateScratch, "debate", "lanzamientos");
    mkdirSync(launchesDir);
    const assignmentIds = new Map<string, number>();

    for (const turn of turns) {
      const selection = orq(
        "seleccionar",
        "--tarea",
        JSON.stringify({
          id: turn.taskId,
          rol: "exploracion",
          categorias: ["arquitectura"],
          complejidad: 2,
          criticidad: "media",
          verificable: true,
          reversible: true,
        }),
        "--capacidad",
        capacity,
        "--ejecucion",
        EXECUTION_ID,
        "--forzar",
        DEBATER_REF,
        "--motivo",
        "debatiente elegido por el usuario",
        "--asignar",
      ) as Selection;

      expect(selection.elegido).toMatchObject({
        proveedor: DEBATER_PROVIDER,
        modelo: DEBATER_MODEL,
      });
      expect(selection.asignacion_id).toEqual(expect.any(Number));
      assignmentIds.set(turn.taskId, selection.asignacion_id!);

      const roundDir = join(debateDir, turn.letter, turn.round);
      const otherLetterDir = join(debateDir, turn.letter === "A" ? "B" : "A");
      const reportPath = join(roundDir, "informe.md");
      const launchDir = join(root, `lanzamiento-${turn.taskId}`);
      const metaPath = join(launchDir, "meta.json");
      const observedPath = join(launchDir, "observed.json");

      const header = {
        modelo: DEBATER_MODEL,
        rol: "exploracion" as const,
        repo: sandbox.projectDir,
        meta: metaPath,
        salida: reportPath,
        scratch: roundDir,
        add_dir: [publicDir],
        briefs: [commonBriefPath],
        asignacion: selection.asignacion_id!,
        solo_lectura: true,
      };
      const track = `Participante: ${turn.letter}. Ronda: ${turn.round}. Perspectiva: ${turn.perspective}.`;
      const prompt = parsePrompt(`${JSON.stringify(header)}\n${track}`);
      if ("error" in prompt) {
        throw new Error(prompt.error);
      }
      const [executable, ...argv] = launchArgv(
        binaries.orq,
        DEBATER_PROVIDER,
        prompt,
      );
      const launch = spawnSync(executable, argv, {
        env: { ...sandbox.environment, FAKE_KIMI_CAPTURE: observedPath },
        cwd: header.repo,
        input: prompt.stdinBrief,
        encoding: "utf8",
      });
      expect(launch.status, launch.stderr).toBe(0);
      const stdoutMeta = JSON.parse(launch.stdout) as LaunchMeta;
      expect(stdoutMeta).toMatchObject({
        estado: "terminado",
        codigo_salida: 0,
        asignacion_id: selection.asignacion_id,
      });
      expect(existsSync(metaPath)).toBe(true);
      expect(existsSync(reportPath)).toBe(true);

      const diskMeta = JSON.parse(readFileSync(metaPath, "utf8")) as LaunchMeta;
      const observed = JSON.parse(
        readFileSync(observedPath, "utf8"),
      ) as ObservedProcess;
      assertIsolatedLaunch(diskMeta, observed, {
        privateScratch,
        cwd: sandbox.projectDir,
        roundDir,
        publicDir,
        otherLetterDir,
        track,
      });
      renameSync(launchDir, join(launchesDir, turn.taskId));

      const measuredBytes = readFileSync(reportPath).length;
      orq(
        "registrar",
        "evaluacion",
        "--datos",
        JSON.stringify({
          asignacion_id: selection.asignacion_id,
          fuente: "orquestador",
          confianza: 0.9,
          resultado: "exito",
          calidad: 0.9,
          notas: `${turn.letter} ${turn.round} ${measuredBytes}/6144`,
        }),
      );
    }

    expect(new Set(assignmentIds.values()).size).toBe(turns.length);

    const r6AssignmentId = assignmentIds.get("R6-B")!;
    for (const sameModelEvaluator of [DEBATER_REF, MIRROR_REF]) {
      const stderr = runOrqRejected(sandbox, [
        "registrar",
        "evaluacion",
        "--datos",
        JSON.stringify({
          asignacion_id: r6AssignmentId,
          fuente: "revision",
          evaluador: sameModelEvaluator,
          confianza: 0.9,
          resultado: "exito",
          calidad: 0.9,
        }),
      ]);
      expect(stderr).toContain("mismo modelo");
    }

    const reviewSelection = orq(
      "seleccionar",
      "--tarea",
      JSON.stringify({
        id: "REV-final",
        rol: "revision",
        categorias: ["revision"],
        complejidad: 2,
        criticidad: "media",
        verificable: true,
        reversible: true,
      }),
      "--capacidad",
      capacity,
      "--ejecucion",
      EXECUTION_ID,
      "--autores",
      [DEBATER_REF, LIGHT_REF, MODERATOR_REF].join(),
      "--asignar",
    ) as Selection;

    expect(reviewSelection.elegido).toMatchObject({
      proveedor: MIRROR_PROVIDER,
      modelo: REVIEWER_MODEL,
    });
    expect(reviewSelection.asignacion_id).toEqual(expect.any(Number));
    for (const ref of [DEBATER_REF, MIRROR_REF, LIGHT_REF, MODERATOR_REF]) {
      expect(reviewSelection.candidatos).toContainEqual(
        expect.objectContaining({
          ref,
          excluido: "mismo modelo que un autor de la tarea",
        }),
      );
    }

    const reviewBrief = join(privateScratch, "debate", "REV-final.md");
    const reviewReport = join(debateDir, "REV-final", "informe.md");
    const reviewMeta = join(launchesDir, "REV-final", "meta.json");
    writeFileSync(
      reviewBrief,
      "Revisión independiente del documento\nSALIDA=0",
    );
    expect(
      orq(
        "lanzar",
        "--proveedor",
        MIRROR_PROVIDER,
        "--modelo",
        REVIEWER_MODEL,
        "--rol",
        "revision",
        "--repo",
        sandbox.projectDir,
        "--salida",
        reviewReport,
        "--brief",
        reviewBrief,
        "--meta",
        reviewMeta,
        "--asignacion",
        String(reviewSelection.asignacion_id),
      ),
    ).toMatchObject({
      estado: "terminado",
      codigo_salida: 0,
      asignacion_id: reviewSelection.asignacion_id,
    });
    orq(
      "registrar",
      "evaluacion",
      "--datos",
      JSON.stringify({
        asignacion_id: reviewSelection.asignacion_id,
        fuente: "orquestador",
        confianza: 0.9,
        resultado: "exito",
        calidad: 0.9,
      }),
    );

    const history = orq("historial", "--ejecucion", EXECUTION_ID, "--json") as {
      asignaciones: HistoryEntry[];
    };
    for (const turn of turns) {
      const entry = history.asignaciones.find(
        (item) => item.tarea_id === turn.taskId,
      );
      expect(entry, turn.taskId).toBeDefined();
      expect(entry).toMatchObject({
        id: assignmentIds.get(turn.taskId),
        intento: 1,
        proveedor: DEBATER_PROVIDER,
        modelo: DEBATER_MODEL,
        estado: "terminado",
        evaluaciones: "orquestador:exito",
      });
    }

    const reviewEntry = history.asignaciones.find(
      (item) => item.tarea_id === "REV-final",
    );
    expect(reviewEntry).toMatchObject({
      id: reviewSelection.asignacion_id,
      intento: 1,
      proveedor: MIRROR_PROVIDER,
      modelo: REVIEWER_MODEL,
      estado: "terminado",
      evaluaciones: "orquestador:exito",
    });

    orq(
      "registrar",
      "fin-ejecucion",
      "--datos",
      JSON.stringify({ id: EXECUTION_ID, estado: "cerrada" }),
    );
  } finally {
    sandbox.remove();
  }
});

test("debate skill files are linked, freeze the activation block, and omit model versions", () => {
  const skillMarkdown = readFileSync(join(SKILL_DIR, "SKILL.md"), "utf8");
  const referencePath = join(SKILL_DIR, "referencias", "debate.md");
  const templatePath = join(SKILL_DIR, "plantillas", "debate.md");

  expect(skillMarkdown).toContain("Debate:");
  expect(skillMarkdown).toContain("(referencias/debate.md)");
  expect(skillMarkdown).toContain("(plantillas/debate.md)");
  expect(existsSync(referencePath)).toBe(true);
  expect(existsSync(templatePath)).toBe(true);

  const reference = readFileSync(referencePath, "utf8");
  const template = readFileSync(templatePath, "utf8");
  const activationMatch = reference.match(
    /## Activación[\s\S]*?```text\r?\n([\s\S]*?)```/,
  );
  expect(activationMatch).not.toBeNull();
  const activationBlock = activationMatch![1];
  for (const key of ACTIVATION_KEYS) {
    expect(activationBlock, key).toContain(key);
  }

  for (const [label, content] of [
    ["referencias/debate.md", reference],
    ["plantillas/debate.md", template],
  ] as const) {
    expect(content.match(MODEL_VERSION) ?? [], label).toEqual([]);
  }
});
