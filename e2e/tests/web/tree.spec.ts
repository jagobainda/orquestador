import type { Locator, Page } from "@playwright/test";

import {
  host,
  subagent,
  type AskedQuestion,
  type ShellCommand,
} from "../../fixtures/fakeHost";
import {
  capture,
  chatDialog,
  expect,
  openConversation,
  orchestratorButton,
  runTree,
  startRun,
  test,
} from "../../fixtures/hosted";

const QUESTION: AskedQuestion[] = [
  {
    question: "¿Sigo con la integración?",
    header: "Integración",
    options: [
      { label: "Sí", description: "" },
      { label: "No", description: "" },
    ],
    multiSelect: false,
  },
];

const explorer = subagent("explorador", "Explore");
const reviewer = subagent("revisor", "revision");
const implementer = subagent("implementador", "implementacion", explorer);

const tests: ShellCommand = {
  id: "toolu_pruebas",
  command: "npm test",
  description: "Ejecuta las pruebas",
  background: false,
};
const failing: ShellCommand = {
  id: "toolu_fallo",
  command: "exit 1",
  description: null,
  background: false,
};
const watcher: ShellCommand = {
  id: "toolu_espera",
  command: "ping -n 70 127.0.0.1",
  description: "Espera en segundo plano",
  background: true,
};
const forgotten: ShellCommand = {
  id: "toolu_olvidado",
  command: "node servidor.js",
  description: "Servidor sin final",
  background: true,
};

const CLOCK = /(\d{1,2}:)?\d{2}:\d{2}$/;

function header(node: Locator): Locator {
  return node.locator("header").first();
}

async function clock(node: Locator): Promise<string> {
  const text = (await header(node).textContent()) ?? "";
  return text.match(CLOCK)?.[0] ?? "";
}

function agentNode(page: Page, title: string): Locator {
  return runTree(page).getByRole("treeitem", { name: new RegExp(`^${title}`) });
}

function consoleNode(page: Page, label: string): Locator {
  return runTree(page)
    .getByRole("treeitem", { name: /^Consola/ })
    .filter({ hasText: label });
}

test("draws parallel and nested subagents with live and final timers and console branches", async ({
  page,
  app,
}) => {
  const reviewDone = app.gate("revision-terminada");
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Reparto el trabajo."),
    ...host.startAgent(explorer, "Explora el código"),
    ...host.startAgent(reviewer, "Revisa el diseño"),
    host.say("Exploro el código.", explorer),
    ...host.startAgent(implementer, "Implementa el cambio"),
    ...host.shell(null, tests),
    host.shellResult(null, tests, "4 pruebas correctas"),
    ...host.shell(reviewer, failing),
    host.shellResult(reviewer, failing, "Código de salida 1", true),
    ...host.shell(implementer, watcher),
    ...host.shell(null, forgotten),
    host.say("Implementación en marcha.", implementer),
    reviewDone.step,
    ...host.finishAgent(reviewer, "Diseño revisado."),
    ...host.ask("pregunta-arbol", QUESTION),
    ...host.backgroundEnded(watcher, 65_000),
    ...host.finishAgent(implementer, "Cambio implementado."),
    ...host.finishAgent(explorer, "Exploración terminada."),
    host.say("Trabajo terminado."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await startRun(page, app, "Reparte el trabajo.");

  const root = agentNode(page, "Orquestador");
  const exploring = agentNode(page, "Exploración");
  const reviewing = agentNode(page, "Revisión");
  const implementing = agentNode(page, "Implementación");

  await expect(consoleNode(page, "Servidor sin final")).toBeVisible();
  await expect(root).toHaveAttribute("aria-level", "1");
  await expect(exploring).toHaveAttribute("aria-level", "2");
  await expect(reviewing).toHaveAttribute("aria-level", "2");
  await expect(implementing).toHaveAttribute("aria-level", "3");
  await expect(
    exploring.getByRole("treeitem", { name: /^Implementación/ }),
  ).toBeVisible();
  await expect(
    reviewing.getByRole("treeitem", { name: /^Implementación/ }),
  ).toHaveCount(0);

  const left = (await header(exploring).boundingBox())!;
  const right = (await header(reviewing).boundingBox())!;
  const nested = (await header(implementing).boundingBox())!;
  expect(Math.abs(left.y - right.y)).toBeLessThan(1);
  expect(right.x).toBeGreaterThanOrEqual(left.x + left.width);
  expect(nested.y).toBeGreaterThan(left.y + left.height);

  await expect(header(reviewing)).toContainText("En curso");
  await expect.poll(() => clock(reviewing)).not.toBe("00:00");
  reviewDone.open();
  await expect(header(reviewing)).toContainText("Completado");
  const reviewTime = await clock(reviewing);
  expect(reviewTime).toMatch(/^00:0[1-9]$/);

  const dialog = chatDialog(page);
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(orchestratorButton(page)).toHaveText("Orquestador 1 pendiente");

  const tested = consoleNode(page, "Ejecuta las pruebas");
  await expect(tested).toHaveAttribute("aria-level", "2");
  await expect(tested).toContainText("Completado");
  await expect(tested).toContainText("npm test");
  await expect(tested).toContainText(/Completado\d{2}:\d{2}/);
  const failed = consoleNode(page, "exit 1");
  await expect(failed).toHaveAttribute("aria-level", "3");
  await expect(failed).toContainText("Fallido");
  const watching = consoleNode(page, "Espera en segundo plano");
  await expect(watching).toHaveAttribute("aria-level", "4");
  await expect(watching).toContainText("En curso");
  await expect(implementing).toContainText("Implementación en marcha.");

  await expect(header(exploring)).toContainText("En curso");
  const liveExplorer = await clock(exploring);
  const liveRoot = await clock(root);
  await expect.poll(() => clock(exploring)).not.toBe(liveExplorer);
  await expect.poll(() => clock(root)).not.toBe(liveRoot);
  await expect(watching).toContainText("En curso");
  expect(await clock(reviewing)).toBe(reviewTime);
  await capture(page, "arbol-subagentes-consola");

  await openConversation(page);
  await dialog
    .getByRole("group", { name: "Integración" })
    .getByRole("radio", { name: "Sí" })
    .check();
  await dialog.getByRole("button", { name: "Responder" }).click();
  await expect(dialog).toContainText("Trabajo terminado.");
  await dialog.getByRole("button", { name: "Cerrar" }).click();

  await expect(watching).toContainText("Completado01:05");
  await expect(header(implementing)).toContainText("Completado");
  await expect(header(exploring)).toContainText("Completado");
  await expect(consoleNode(page, "Servidor sin final")).toContainText(
    "En curso",
  );

  await openConversation(page);
  await dialog.getByRole("button", { name: "Detener orquestador" }).click();
  await dialog.getByRole("button", { name: "Sí, detener" }).click();
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(consoleNode(page, "Servidor sin final")).toContainText(
    "Desconocido",
  );
  const finalExplorer = await clock(exploring);
  const finalRoot = await clock(root);
  await page.waitForTimeout(1_500);
  expect(await clock(exploring)).toBe(finalExplorer);
  expect(await clock(root)).toBe(finalRoot);
  expect(await clock(reviewing)).toBe(reviewTime);
  await expect(watching).toContainText("Completado01:05");

  await page.getByRole("button", { name: "Nueva ejecución" }).click();
  await expect(runTree(page)).toHaveCount(0);
  await expect(
    page.getByRole("textbox", { name: "Prompt del orquestador" }),
  ).toBeVisible();
});
