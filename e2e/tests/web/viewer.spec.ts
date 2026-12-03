import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { host } from "../../fixtures/fakeHost";
import {
  capture,
  conversation,
  expect,
  openConversation,
  runTree,
  startRun,
  test,
  type App,
} from "../../fixtures/hosted";

function workerScript(app: App, brief: string) {
  const path = (name: string) => join(app.projectDir, name);
  writeFileSync(path("brief.md"), brief);
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Lanzo un trabajador y un subagente."),
    ...host.launchWorker([
      "orq",
      "lanzar",
      "--proveedor",
      "sim",
      "--modelo",
      "a",
      "--rol",
      "implementacion",
      "--repo",
      app.projectDir,
      "--salida",
      path("informe.md"),
      "--brief",
      path("brief.md"),
      "--meta",
      path("meta.json"),
    ]),
    ...host.nativeAgent("agente-explorador", "Explora la estructura", [
      "Reviso la estructura del proyecto.",
      "Estructura revisada.",
    ]),
    ...host.awaitWorkers(),
    host.say("Trabajo terminado."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
}

test("shows the live worker tree with read-only transcripts and no worker input", async ({
  page,
  app,
}) => {
  workerScript(app, "Implementa la tarea de ejemplo.\nDORMIR=4\n");
  await startRun(page, app, "Reparte el trabajo.");

  const tree = runTree(page);
  const items = tree.getByRole("treeitem");
  const orchestrator = tree.getByRole("treeitem", { name: /^Orquestador/ });
  const worker = tree.getByRole("treeitem", { name: /^Implementación/ });
  const task = tree.getByRole("treeitem", { name: /^Sin rol/ });
  const launch = tree.getByRole("treeitem", { name: /^Consola/ });

  await expect(worker).toContainText("sim · a · alto");
  await expect(worker).toContainText("En curso");
  await expect(orchestrator).toHaveAttribute("aria-level", "1");
  await expect(worker).toHaveAttribute("aria-level", "2");
  await expect(task).toHaveAttribute("aria-level", "2");
  await expect(launch).toHaveAttribute("aria-level", "2");
  await expect(launch).toContainText("Lanza un trabajador");

  const taskLog = task.getByRole("log", { name: "Transcripción: Sin rol" });
  await expect(taskLog).toContainText("Reviso la estructura del proyecto.");
  await expect(taskLog).toContainText("Estructura revisada.");
  await expect(
    worker.getByRole("log", { name: "Transcripción: Implementación" }),
  ).toBeVisible();
  await capture(page, "subagentes-en-curso");

  await expect(worker).toContainText("Completado", { timeout: 20_000 });
  await expect(worker).toContainText("Código de salida0");
  await worker.locator("summary", { hasText: "Informe" }).click();
  await expect(worker).toContainText("Implementa la tarea de ejemplo.");
  await expect(launch).toContainText("Completado");
  await expect(items).toHaveCount(4);

  for (const role of ["textbox", "button", "checkbox", "radio"] as const) {
    await expect(tree.getByRole(role)).toHaveCount(0);
  }
  await expect(tree.locator("form, input, textarea, select")).toHaveCount(0);
  await capture(page, "subagentes");
  await openConversation(page);
  await expect(conversation(page)).toContainText("Trabajo terminado.");
});

test("shows the stdout of the simulated worker in its transcript", async ({
  page,
  app,
}) => {
  workerScript(app, "ECO=Trabajador simulado en marcha\nDORMIR=1\n");
  await startRun(page, app, "Reparte el trabajo.");
  await expect(
    runTree(page).getByRole("log", { name: "Transcripción: Implementación" }),
  ).toContainText("Trabajador simulado en marcha");
});
