import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";

import type { Page } from "@playwright/test";

import { fetchApi } from "../../fixtures/app";
import { host, subagent, type AskedQuestion } from "../../fixtures/fakeHost";
import {
  capture,
  chatDialog,
  conversation,
  expect,
  hostLaunches,
  launchFromStart,
  openConversation,
  openProject,
  orchestratorButton,
  promptField,
  runTree,
  test,
} from "../../fixtures/hosted";

const QUESTION: AskedQuestion[] = [
  {
    question: "¿Publico los cambios de A?",
    header: "Publicar",
    options: [
      { label: "Sí", description: "" },
      { label: "No", description: "" },
    ],
    multiSelect: false,
  },
];

async function startViaApi(
  page: Page,
  projectId: string,
): Promise<{ status: number; body: { error?: { code: string } } }> {
  return page.evaluate(async (projectId) => {
    const response = await fetch("/api/v1/runs", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-Orq-Session": sessionStorage.getItem("orq-session") ?? "",
      },
      body: JSON.stringify({
        projectId,
        prompt: "Otra vez.",
        model: "claude-opus-5-5",
      }),
    });
    return { status: response.status, body: await response.json() };
  }, projectId);
}

test("runs one orchestrator per project in parallel and keeps each project's state", async ({
  page,
  app,
}) => {
  const first = app.projectDir;
  const second = join(dirname(first), "segundo proyecto");
  mkdirSync(second);
  const explorer = subagent("explorador-a", "Explore");
  const askA = app.gate("preguntar-a");
  const sidebar = (path: string) => page.getByRole("button", { name: path });
  const switchTo = async (path: string) => {
    await sidebar(path).click();
    await expect(sidebar(path)).toHaveAttribute("aria-current", "true");
  };

  app.script([
    ...host.initialize(),
    ...host.firstTurn("A en marcha."),
    ...host.startAgent(explorer, "Explora A"),
    host.say("Explorando A.", explorer),
    askA.step,
    ...host.ask("pregunta-a", QUESTION),
    host.say("A continúa."),
    ...host.finishAgent(explorer, "A explorado."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await openProject(page, first);
  await launchFromStart(page, "Tarea A");
  const explorerNode = runTree(page).getByRole("treeitem", {
    name: /^Exploración/,
  });
  await expect(explorerNode).toBeVisible();
  await expect.poll(() => hostLaunches(app).length).toBe(1);

  app.script([
    ...host.initialize(),
    ...host.firstTurn("B en marcha."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await openProject(page, second);
  await promptField(page).fill("Borrador de B");
  await switchTo(first);
  await expect(explorerNode).toBeVisible();
  await switchTo(second);
  await expect(promptField(page)).toHaveValue("Borrador de B");

  const { projects } = (await fetchApi(page, "/projects")).body as {
    projects: { id: string; path: string }[];
  };
  const firstId = projects.find((project) => project.path === first)!.id;
  const busy = await startViaApi(page, firstId);
  expect(busy.status).toBe(409);
  expect(busy.body.error?.code).toBe("project_busy");

  await page.getByRole("button", { name: "Iniciar orquestador" }).click();
  await expect(runTree(page)).toBeVisible();
  await expect.poll(() => hostLaunches(app).length).toBe(2);
  const active = (await fetchApi(page, "/active-runs")).body as {
    activeRuns: { projectId: string }[];
  };
  expect(active.activeRuns).toHaveLength(2);
  expect(active.activeRuns[0].projectId).toBe(firstId);

  askA.open();
  await expect(sidebar(first)).toContainText("En curso");
  await expect(sidebar(first)).toContainText("1 pendiente");
  await expect(sidebar(second)).toContainText("En curso");
  await expect(sidebar(second)).not.toContainText("pendiente");
  await expect(chatDialog(page)).toHaveCount(0);
  await capture(page, "barra-lateral-dos-proyectos");

  await switchTo(first);
  await expect(explorerNode).toBeVisible();
  await expect(chatDialog(page)).toHaveCount(0);
  await expect(orchestratorButton(page)).toHaveText("Orquestador 1 pendiente");

  await switchTo(second);
  let dialog = await openConversation(page);
  await expect(conversation(page)).toContainText("B en marcha.");
  await dialog.getByRole("button", { name: "Detener orquestador" }).click();
  await dialog.getByRole("button", { name: "Sí, detener" }).click();
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(
    page.getByRole("button", { name: "Nueva ejecución" }),
  ).toBeVisible();
  await expect(sidebar(second)).not.toContainText("En curso");
  await expect(sidebar(first)).toContainText("En curso");
  await expect(sidebar(first)).toContainText("1 pendiente");

  await switchTo(first);
  dialog = await openConversation(page);
  await dialog
    .getByRole("group", { name: "Publicar" })
    .getByRole("radio", { name: "Sí" })
    .check();
  await dialog.getByRole("button", { name: "Responder" }).click();
  await expect(conversation(page)).toContainText("A continúa.");
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(sidebar(first)).not.toContainText("pendiente");
  await expect(sidebar(first)).toContainText("En curso");

  await switchTo(second);
  await page.getByRole("button", { name: "Nueva ejecución" }).click();
  await expect(promptField(page)).toHaveValue("");
});
