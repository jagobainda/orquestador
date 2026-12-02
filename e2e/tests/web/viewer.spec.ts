import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { host } from "../../fixtures/fakeHost";
import {
  capture,
  conversation,
  expect,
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

  const viewer = page.getByRole("region", { name: "Subagentes" });
  const tree = viewer.getByRole("tree", {
    name: "Trabajadores de la ejecución",
  });
  const items = tree.getByRole("treeitem");
  const orchestrator = items.filter({ hasText: "Orquestador" });
  const worker = items.filter({ hasText: "Implementación" });
  const task = items.filter({ hasText: "Sin rol" });

  await expect(worker).toContainText("sim · a · alto");
  await expect(worker).toContainText("En curso");
  await expect(orchestrator).toHaveAttribute("aria-level", "1");
  await expect(worker).toHaveAttribute("aria-level", "2");
  await expect(task).toHaveAttribute("aria-level", "2");

  await task.click();
  const taskLog = viewer.getByRole("log", { name: "Transcripción: Sin rol" });
  await expect(taskLog).toContainText("Reviso la estructura del proyecto.");
  await expect(taskLog).toContainText("Estructura revisada.");

  await worker.click();
  await expect(viewer.getByRole("heading", { level: 3 })).toContainText(
    "launch:",
  );
  await capture(page, "subagentes-en-curso");
  await expect(worker).toContainText("Completado", { timeout: 20_000 });
  await expect(viewer).toContainText("Código de salida0");
  await viewer.locator("summary", { hasText: "Informe" }).click();
  await expect(viewer).toContainText("Implementa la tarea de ejemplo.");
  await expect(conversation(page)).toContainText("Trabajo terminado.");
  await expect(items).toHaveCount(3);

  for (const role of ["textbox", "button", "checkbox", "radio"] as const) {
    await expect(viewer.getByRole(role)).toHaveCount(0);
  }
  await expect(viewer.locator("form, input, textarea, select")).toHaveCount(0);
  await capture(page, "subagentes");
});

test("shows the stdout of the simulated worker in its transcript", async ({
  page,
  app,
}) => {
  workerScript(app, "ECO=Trabajador simulado en marcha\nDORMIR=1\n");
  await startRun(page, app, "Reparte el trabajo.");
  const viewer = page.getByRole("region", { name: "Subagentes" });
  await viewer
    .getByRole("treeitem")
    .filter({ hasText: "Implementación" })
    .click();
  await expect(
    viewer.getByRole("log", { name: "Transcripción: Implementación" }),
  ).toContainText("Trabajador simulado en marcha");
});
