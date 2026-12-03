import type { Locator } from "@playwright/test";

import { fetchApi } from "../../fixtures/app";
import { host } from "../../fixtures/fakeHost";
import {
  capture,
  expect,
  hostLaunches,
  launchFromStart,
  modelField,
  openProject,
  promptField,
  runOrq,
  runTree,
  test,
} from "../../fixtures/hosted";

interface OrchestratorModels {
  models: { id: string; name: string }[];
  defaultModel: string | null;
}

async function height(locator: Locator): Promise<number> {
  return (await locator.boundingBox())!.height;
}

function flagValue(args: string[], flag: string): string[] {
  return args.flatMap((arg, index) => (arg === flag ? [args[index + 1]] : []));
}

test("starts from a single orchestrator card with a growing prompt and the chosen model in bypass mode", async ({
  page,
  app,
}) => {
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Empiezo."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  const start = page.getByRole("button", { name: "Iniciar orquestador" });
  const card = page.getByRole("heading", { name: "Orquestador", exact: true });

  await expect(
    page.getByText("Elige un proyecto en la barra lateral."),
  ).toBeVisible();
  await expect(start).toBeDisabled();

  await openProject(page, app.projectDir);
  await expect(card).toHaveCount(1);
  await expect(runTree(page)).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Subagentes" })).toHaveCount(
    0,
  );
  const { body } = await fetchApi(page, "/orchestrator-models");
  const models = body as OrchestratorModels;
  expect(models.defaultModel).toBe(models.models[0].id);
  await expect(modelField(page)).toHaveValue(models.models[0].id);
  await expect(modelField(page).getByRole("option")).toHaveText(
    models.models.map((model) => model.name),
  );
  await expect(start).toBeDisabled();
  await capture(page, "inicial-vacia");

  const prompt = promptField(page);
  const empty = await height(prompt);
  await prompt.fill(
    Array.from({ length: 8 }, (_, line) => `Paso ${line + 1}`).join("\n"),
  );
  const grown = await height(prompt);
  expect(grown).toBeGreaterThan(empty);
  await prompt.fill(
    Array.from({ length: 200 }, (_, line) => `Requisito ${line + 1}`).join(
      "\n",
    ),
  );
  const capped = await height(prompt);
  expect(capped).toBeGreaterThan(grown);
  const overflow = await prompt.evaluate(
    (element) => element.scrollHeight - element.clientHeight,
  );
  expect(overflow).toBeGreaterThan(0);
  await expect(start).toBeInViewport();
  await expect(modelField(page)).toBeInViewport();
  await capture(page, "inicial-prompt-largo");

  const chosen = models.models[1].id;
  await launchFromStart(page, "Implementa la tarea.", chosen);
  await expect(card).toHaveCount(0);
  await expect(promptField(page)).toHaveCount(0);

  await expect.poll(() => hostLaunches(app).length).toBe(1);
  const [args] = hostLaunches(app);
  expect(flagValue(args, "--model")).toEqual([chosen]);
  expect(flagValue(args, "--permission-mode")).toEqual(["bypassPermissions"]);
  expect(flagValue(args, "--permission-prompt-tool")).toEqual(["stdio"]);
  expect(args.filter((arg) => arg.includes("dangerously"))).toEqual([]);
});

test("disables the start without enabled Claude models", async ({
  page,
  app,
}) => {
  runOrq(app, ["proveedor", "desactivar", "claude"]);
  await page.reload();
  await openProject(page, app.projectDir);
  await promptField(page).fill("Implementa la tarea.");
  await expect(
    page.getByText("No hay modelos de Claude habilitados."),
  ).toBeVisible();
  await expect(modelField(page)).toBeDisabled();
  await expect(
    page.getByRole("button", { name: "Iniciar orquestador" }),
  ).toBeDisabled();
});

test("reloads the models when the chosen one was disabled meanwhile", async ({
  page,
  app,
}) => {
  await openProject(page, app.projectDir);
  const model = await modelField(page).inputValue();
  await promptField(page).fill("Implementa la tarea.");
  runOrq(app, ["proveedor", "desactivar", "claude"]);
  await page.getByRole("button", { name: "Iniciar orquestador" }).click();
  await expect(
    page.getByText(
      `El modelo «${model}» no está habilitado para el orquestador.`,
    ),
  ).toBeVisible();
  await expect(
    page.getByText("No hay modelos de Claude habilitados."),
  ).toBeVisible();
  await expect(modelField(page)).toBeDisabled();
  expect(hostLaunches(app)).toEqual([]);
});
