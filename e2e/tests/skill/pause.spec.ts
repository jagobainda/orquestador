import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { expect, test } from "@playwright/test";

import { binaries, stopProcessTree } from "../../fixtures/app";
import {
  createSandbox,
  runOrq,
  seedConfiguration,
  type Sandbox,
} from "../../fixtures/hosted";

interface Progress {
  ejecucion: string;
  porcentaje: number;
  restante_min: { min: number; max: number } | null;
  terminadas: number;
  total: number;
  en_curso: string[];
  texto: string;
}

interface LaunchMeta {
  estado: string;
  causa_fallo?: string;
  codigo_salida?: number | null;
  pid?: number;
  asignacion_id?: number;
}

interface PlanTask {
  id: string;
  fase: string;
  estado: string;
  archivos: string[];
  solo_lectura: boolean;
  modelo?: string;
  sesion?: string;
  complejidad: number;
}

interface StatsRow {
  proveedor: string;
  modelo: string;
  categoria: string;
  fallos_operativos: number;
}

interface SelectionResult {
  accion: string;
  elegido: { proveedor: string; modelo: string } | null;
}

interface Policy {
  escalado: {
    max_intentos_tarea: number;
  };
}

interface LaunchedWorker {
  child: ChildProcess;
  output: Promise<{ code: number | null; stdout: string; stderr: string }>;
}

interface StartedWorker {
  workerPid: number;
  grandchildPid: number;
}

function writeJson(path: string, value: unknown): string {
  writeFileSync(path, JSON.stringify(value));
  return path;
}

function readJsonIfReady<T>(path: string): T | undefined {
  if (!existsSync(path)) {
    return undefined;
  }
  try {
    return JSON.parse(readFileSync(path, "utf8")) as T;
  } catch {
    return undefined;
  }
}

function readPidIfReady(path: string): number | undefined {
  if (!existsSync(path)) {
    return undefined;
  }
  const parsed = Number.parseInt(readFileSync(path, "utf8").trim(), 10);
  return Number.isInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function isProcessAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

async function waitUntil<T>(
  read: () => T | undefined,
  label: string,
  timeoutMs = 15_000,
  intervalMs = 50,
): Promise<T> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const value = read();
    if (value !== undefined) {
      return value;
    }
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
  throw new Error(`tiempo agotado esperando ${label}`);
}

function runOrqWithExit(
  sandbox: Sandbox,
  args: string[],
  expectedStatus: number,
): unknown {
  const result = spawnSync(binaries.orq, args, {
    env: sandbox.environment,
    encoding: "utf8",
  });
  expect(result.status, result.stderr).toBe(expectedStatus);
  return JSON.parse(result.stdout);
}

function spawnOrq(
  sandbox: Sandbox,
  args: string[],
  tracked: ChildProcess[],
): LaunchedWorker {
  const child = spawn(binaries.orq, args, {
    env: sandbox.environment,
    stdio: ["ignore", "pipe", "pipe"],
  });
  tracked.push(child);
  const stdoutChunks: Buffer[] = [];
  const stderrChunks: Buffer[] = [];
  child.stdout.on("data", (chunk: Buffer) => stdoutChunks.push(chunk));
  child.stderr.on("data", (chunk: Buffer) => stderrChunks.push(chunk));
  const output = new Promise<{
    code: number | null;
    stdout: string;
    stderr: string;
  }>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code) =>
      resolve({
        code,
        stdout: Buffer.concat(stdoutChunks).toString("utf8"),
        stderr: Buffer.concat(stderrChunks).toString("utf8"),
      }),
    );
  });
  return { child, output };
}

function seedDurationBaseline(
  record: (kind: string, data: Record<string, unknown>) => unknown,
): void {
  record("ejecucion", {
    id: "E0",
    orquestador_proveedor: "sim",
    orquestador_modelo: "a",
  });
  const samples = [
    {
      id: "B1",
      rol: "exploracion",
      categorias: ["investigacion"],
      complejidad: 2,
      duracion_s: 400,
    },
    {
      id: "B2",
      rol: "exploracion",
      categorias: ["investigacion"],
      complejidad: 2,
      duracion_s: 400,
    },
    {
      id: "B3",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 3,
      duracion_s: 700,
    },
    {
      id: "B4",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 2,
      duracion_s: 700,
    },
  ];
  for (const sample of samples) {
    record("tarea", {
      ejecucion_id: "E0",
      id: sample.id,
      rol: sample.rol,
      categorias: sample.categorias,
      complejidad: sample.complejidad,
      criticidad: "media",
    });
    const { asignacion_id } = record("asignacion", {
      ejecucion_id: "E0",
      tarea_id: sample.id,
      proveedor: "sim",
      modelo: "a",
      esfuerzo: "alto",
      adaptador: "simulado",
    }) as { asignacion_id: number };
    record("cierre", {
      asignacion_id,
      estado: "terminado",
      duracion_s: sample.duracion_s,
      codigo_salida: 0,
    });
  }
  record("fin-ejecucion", { id: "E0", estado: "cerrada" });
}

test("pause and progress: tracks progress across work, cancels cleanly without spending attempts, and reaches 100 % on close", async () => {
  const sandbox = createSandbox();
  const activeProcesses: ChildProcess[] = [];
  try {
    seedConfiguration(sandbox.dataDir);
    const policy = JSON.parse(
      readFileSync(join(sandbox.dataDir, "politica.json"), "utf8"),
    ) as Policy;
    const maxAttempts = policy.escalado.max_intentos_tarea;
    const orq = (...args: string[]) => runOrq(sandbox, args);
    const record = (kind: string, data: Record<string, unknown>) =>
      orq("registrar", kind, "--datos", JSON.stringify(data));
    const scratch = join(dirname(sandbox.dataDir), "scratch");
    mkdirSync(scratch);
    const capacity = join(scratch, "capacidad.json");
    const planPath = join(scratch, "plan.json");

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
    seedDurationBaseline(record);

    record("ejecucion", {
      id: "E1",
      orquestador_proveedor: "sim",
      orquestador_modelo: "a",
      scratchpad: scratch,
    });
    record("tarea", {
      ejecucion_id: "E1",
      id: "T1",
      rol: "exploracion",
      categorias: ["investigacion"],
      complejidad: 2,
      criticidad: "media",
    });
    record("tarea", {
      ejecucion_id: "E1",
      id: "T2",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 3,
      criticidad: "media",
    });
    record("tarea", {
      ejecucion_id: "E1",
      id: "T3",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 2,
      criticidad: "media",
    });

    const planTasks: PlanTask[] = [
      {
        id: "T1",
        fase: "exploracion",
        estado: "pendiente",
        archivos: [],
        solo_lectura: true,
        complejidad: 2,
      },
      {
        id: "T2",
        fase: "pistas",
        estado: "pendiente",
        archivos: ["src/t2.ts"],
        solo_lectura: false,
        complejidad: 3,
      },
      {
        id: "T3",
        fase: "pistas",
        estado: "pendiente",
        archivos: ["src/t3.ts"],
        solo_lectura: false,
        complejidad: 2,
      },
    ];
    const savePlan = () => writeJson(planPath, { tareas: planTasks });
    const progress = () =>
      orq("progreso", "--plan", planPath, "--ejecucion", "E1") as Progress;
    const assign = (taskId: string) =>
      (
        record("asignacion", {
          ejecucion_id: "E1",
          tarea_id: taskId,
          proveedor: "sim",
          modelo: "a",
          esfuerzo: "alto",
          adaptador: "simulado",
        }) as { asignacion_id: number }
      ).asignacion_id;
    const launchArgs = (
      role: string,
      brief: string,
      meta: string,
      report: string,
      assignmentId: number,
    ) => [
      "lanzar",
      "--proveedor",
      "sim",
      "--modelo",
      "a",
      "--rol",
      role,
      "--repo",
      sandbox.projectDir,
      "--salida",
      report,
      "--brief",
      brief,
      "--meta",
      meta,
      "--asignacion",
      String(assignmentId),
    ];

    const runCompletedWorker = (
      label: string,
      role: string,
      assignmentId: number,
    ) => {
      const briefPath = join(scratch, `${label}.md`);
      writeFileSync(briefPath, `Encargo ${label}\nSALIDA=0`);
      expect(
        orq(
          ...launchArgs(
            role,
            briefPath,
            join(scratch, `${label}.meta.json`),
            join(scratch, `${label}.informe.md`),
            assignmentId,
          ),
        ),
      ).toMatchObject({
        estado: "terminado",
        codigo_salida: 0,
        asignacion_id: assignmentId,
      });
    };

    savePlan();
    expect(orq("validar-plan", planPath)).toMatchObject({ errores: [] });

    const initial = progress();
    expect(initial).toMatchObject({
      ejecucion: "E1",
      porcentaje: 0,
      terminadas: 0,
      total: 3,
      en_curso: [],
    });
    expect(initial.restante_min).not.toBeNull();
    expect(initial.texto).toContain("**Progreso: ~0 %");
    expect(initial.texto).toContain("0 de 3 tareas terminadas");
    expect(initial.texto).not.toContain("en curso:");

    const t1Assignment = assign("T1");
    planTasks[0].estado = "en_curso";
    planTasks[0].modelo = "sim/a";
    planTasks[0].sesion = "T1";
    savePlan();
    runCompletedWorker("T1", "exploracion", t1Assignment);
    planTasks[0].estado = "terminado";
    savePlan();

    const afterT1 = progress();
    expect(afterT1.porcentaje).toBeGreaterThan(0);
    expect(afterT1.porcentaje).toBeLessThan(100);
    expect(afterT1.terminadas).toBe(1);
    expect(afterT1.total).toBe(3);
    expect(afterT1.en_curso).toEqual([]);
    expect(afterT1.texto).toContain("1 de 3 tareas terminadas");

    const runPauseCut = async (
      label: string,
      whileRunning?: (started: StartedWorker) => void,
    ) => {
      const assignmentId = assign("T2");
      const briefPath = join(scratch, `${label}.md`);
      const metaPath = join(scratch, `${label}.meta.json`);
      const reportPath = join(scratch, `${label}.informe.md`);
      writeFileSync(briefPath, `Encargo ${label}\nHIJO\nDORMIR=60`);

      const launched = spawnOrq(
        sandbox,
        launchArgs(
          "implementacion",
          briefPath,
          metaPath,
          reportPath,
          assignmentId,
        ),
        activeProcesses,
      );
      const orqPid = launched.child.pid;
      expect(orqPid).toBeGreaterThan(0);

      const started = await waitUntil<StartedWorker>(() => {
        if (launched.child.exitCode !== null) {
          throw new Error(
            `orq lanzar terminó antes de arrancar con código ${launched.child.exitCode}`,
          );
        }
        const meta = readJsonIfReady<LaunchMeta>(metaPath);
        const grandchildPid = readPidIfReady(`${reportPath}.hijo`);
        if (
          meta?.estado === "en_curso" &&
          typeof meta.pid === "number" &&
          meta.pid > 0 &&
          grandchildPid !== undefined
        ) {
          return { workerPid: meta.pid, grandchildPid };
        }
        return undefined;
      }, `arranque de ${label}`);

      expect(isProcessAlive(orqPid!)).toBe(true);
      expect(isProcessAlive(started.workerPid)).toBe(true);
      expect(isProcessAlive(started.grandchildPid)).toBe(true);

      whileRunning?.(started);

      expect(orq("cancelar", "--meta", metaPath)).toEqual({
        solicitado: true,
        meta: metaPath,
      });

      const finished = await launched.output;
      expect(finished.code, finished.stderr).toBe(1);
      const stdoutMeta = JSON.parse(finished.stdout) as LaunchMeta;
      expect(stdoutMeta).toMatchObject({
        estado: "cancelado",
        causa_fallo: "infraestructura",
        asignacion_id: assignmentId,
      });
      const storedMeta = JSON.parse(
        readFileSync(metaPath, "utf8"),
      ) as LaunchMeta;
      expect(storedMeta).toMatchObject({
        estado: "cancelado",
        causa_fallo: "infraestructura",
        pid: started.workerPid,
      });

      await waitUntil(
        () => (!isProcessAlive(orqPid!) ? true : undefined),
        `cierre del proceso orq de ${label}`,
      );
      await waitUntil(
        () => (!isProcessAlive(started.workerPid) ? true : undefined),
        `cierre del trabajador de ${label}`,
      );
      await waitUntil(
        () => (!isProcessAlive(started.grandchildPid) ? true : undefined),
        `cierre del proceso hijo de ${label}`,
      );

      expect(
        record("cierre", {
          asignacion_id: assignmentId,
          estado: "cancelado",
          causa_fallo: "infraestructura",
          aviso: "pausa",
        }),
      ).toEqual({ ok: true });
    };

    planTasks[1].estado = "en_curso";
    planTasks[1].modelo = "sim/a";
    planTasks[1].sesion = "T2";
    savePlan();

    await runPauseCut("T2-pausa-1", () => {
      const running = progress();
      expect(running.terminadas).toBe(1);
      expect(running.total).toBe(3);
      expect(running.en_curso).toEqual(["T2"]);
      expect(running.texto).toContain(
        "1 de 3 tareas terminadas · en curso: T2",
      );
    });

    const paused = progress();
    expect(paused.terminadas).toBe(1);
    expect(paused.total).toBe(3);
    expect(paused.en_curso).toEqual([]);
    expect(paused.texto).toContain("1 de 3 tareas terminadas");
    expect(paused.texto).not.toContain("en curso:");

    for (let cut = 2; cut <= maxAttempts + 1; cut += 1) {
      await runPauseCut(`T2-pausa-${cut}`);
    }

    expect(orq("stats", "--json")).toEqual([]);

    const t2FailedAssignment = assign("T2");
    const t2FailedBrief = join(scratch, "T2-fallo.md");
    writeFileSync(t2FailedBrief, "Encargo T2 fallo\nSALIDA=1");
    expect(
      runOrqWithExit(
        sandbox,
        launchArgs(
          "implementacion",
          t2FailedBrief,
          join(scratch, "T2-fallo.meta.json"),
          join(scratch, "T2-fallo.informe.md"),
          t2FailedAssignment,
        ),
        1,
      ),
    ).toMatchObject({
      estado: "fallido",
      codigo_salida: 1,
      asignacion_id: t2FailedAssignment,
    });
    expect(
      record("cierre", {
        asignacion_id: t2FailedAssignment,
        estado: "fallido",
        causa_fallo: "implementacion",
      }),
    ).toEqual({ ok: true });

    const t2TaskPath = writeJson(join(scratch, "T2.json"), {
      id: "T2",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 3,
      criticidad: "media",
      verificable: true,
      reversible: true,
    });
    const afterRealFailure = orq(
      "seleccionar",
      "--tarea",
      t2TaskPath,
      "--capacidad",
      capacity,
      "--ejecucion",
      "E1",
      "--fallo",
      "sim/a:implementacion",
    ) as SelectionResult;
    expect(afterRealFailure.accion).not.toBe("detener");
    expect(afterRealFailure.elegido).toMatchObject({
      proveedor: "sim",
      modelo: "a",
    });

    const stats = orq("stats", "--json") as StatsRow[];
    expect(stats).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          proveedor: "sim",
          modelo: "a",
          categoria: "implementacion",
          fallos_operativos: 0,
        }),
      ]),
    );
    for (const row of stats) {
      expect(row.fallos_operativos).toBe(0);
    }

    runCompletedWorker("T2-reanudado", "implementacion", assign("T2"));
    planTasks[1].estado = "terminado";
    savePlan();

    const t3Assignment = assign("T3");
    planTasks[2].estado = "en_curso";
    planTasks[2].modelo = "sim/a";
    planTasks[2].sesion = "T3";
    savePlan();
    runCompletedWorker("T3", "implementacion", t3Assignment);
    planTasks[2].estado = "terminado";
    savePlan();

    const allDoneOpen = progress();
    expect(allDoneOpen.terminadas).toBe(3);
    expect(allDoneOpen.total).toBe(3);
    expect(allDoneOpen.en_curso).toEqual([]);
    expect(allDoneOpen.porcentaje).toBeGreaterThan(0);
    expect(allDoneOpen.porcentaje).toBeLessThanOrEqual(95);
    expect(allDoneOpen.texto).toContain("3 de 3 tareas terminadas");
    expect(allDoneOpen.texto).not.toContain("**Progreso: 100 %**");

    expect(record("fin-ejecucion", { id: "E1", estado: "cerrada" })).toEqual({
      ok: true,
    });

    const closed = progress();
    expect(closed).toEqual({
      ejecucion: "E1",
      porcentaje: 100,
      restante_min: { min: 0, max: 0 },
      terminadas: 3,
      total: 3,
      en_curso: [],
      texto: "**Progreso: 100 %**\n3 de 3 tareas terminadas",
    });
  } finally {
    for (const child of activeProcesses) {
      await stopProcessTree(child);
    }
    sandbox.remove();
  }
});
