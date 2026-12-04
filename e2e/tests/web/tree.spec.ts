import { writeFileSync } from "node:fs";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import {
  host,
  subagent,
  type AskedQuestion,
  type PlanTask,
  type ShellCommand,
  type Subagent,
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

function agentById(page: Page, agent: Subagent): Locator {
  return runTree(page).locator(`[data-node-id="task:${agent.id}"]`);
}

function filter(node: Locator, name: string | RegExp): Locator {
  return node.locator(":scope > div").getByRole("checkbox", { name });
}

const SHOW_COMPLETED = /^Mostrar completadas \(\d+\)$/;
const SHOW_TRANSCRIPT = "Mostrar conversación";

async function overflow(element: Locator) {
  return element.evaluate((node) => ({
    horizontal: node.scrollWidth > node.clientWidth,
    vertical: node.scrollHeight > node.clientHeight,
  }));
}

const FITS = { horizontal: false, vertical: false };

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
  await expect(tested).toHaveCount(0);
  await expect(consoleNode(page, "exit 1")).toHaveCount(0);
  await expect(implementing).not.toContainText("Implementación en marcha.");
  await filter(root, "Mostrar completadas (1)").check();
  await filter(reviewing, "Mostrar completadas (1)").check();
  await filter(implementing, SHOW_TRANSCRIPT).check();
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

  await expect(watching).toHaveCount(0);
  await filter(implementing, "Mostrar completadas (1)").check();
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

const lead = subagent("lider", "Explore");
const team = [
  lead,
  subagent("implementador-a", "implementacion"),
  subagent("revisor-a", "revision"),
  subagent("integrador", "integracion"),
  subagent("implementador-b", "implementacion"),
  subagent("explorador-b", "Explore"),
  subagent("implementador-c", "implementacion"),
];
const detail = subagent("detalle-a", "implementacion", lead);
const check = subagent("detalle-b", "revision", lead);

const PHASES: Record<string, string> = {
  Explore: "exploracion",
  implementacion: "pistas",
  revision: "revision",
  integracion: "integracion",
};

const planTask = (agent: Subagent): PlanTask => ({
  id: `T-${agent.id}`,
  phase: PHASES[agent.type],
  files: [
    `crates/orq-server/src/${agent.id}/mod.rs`,
    `web/src/features/${agent.id}/View.tsx`,
    `e2e/tests/web/${agent.id}.spec.ts`,
  ],
});

const shellCommand = (
  id: string,
  description: string,
  background = false,
): ShellCommand => ({
  id: `toolu_${id}`,
  command: `npm run ${id}`,
  description,
  background,
});

const rootTests = shellCommand("pruebas", "Pruebas del orquestador");
const rootWatch = shellCommand(
  "vigilancia",
  "Vigilancia del orquestador",
  true,
);
const leadBuild = shellCommand("compilacion", "Compilación del líder");
const devServer = shellCommand("servidor", "Servidor de desarrollo", true);
const unitTests = shellCommand("unidad", "Pruebas unitarias");
const lint = shellCommand("lint", "Revisión de estilo");

test("fits eight subagents and two nested ones without scrolling and filters each card", async ({
  page,
  app,
}) => {
  const path = (name: string) => join(app.projectDir, name);
  writeFileSync(path("brief.md"), "Revisa la pista B.\n");
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Reparto el equipo."),
    host.plan([...team, detail, check].map(planTask)),
    ...team.flatMap((agent, index) =>
      host.startAgent(agent, `[T-${agent.id}] Tarea ${index + 1}`),
    ),
    ...host.startAgent(detail, `[T-${detail.id}] Detalle del líder`),
    ...host.startAgent(check, `[T-${check.id}] Comprobación del líder`),
    ...host.launchWorker([
      "orq",
      "lanzar",
      "--proveedor",
      "sim",
      "--modelo",
      "a",
      "--rol",
      "revision",
      "--repo",
      app.projectDir,
      "--salida",
      path("informe.md"),
      "--brief",
      path("brief.md"),
      "--meta",
      path("meta.json"),
    ]),
    ...[...team, detail, check].map((agent) =>
      host.say(`Avance de ${agent.id}.`, agent),
    ),
    ...host.shell(null, rootTests),
    host.shellResult(null, rootTests, "Pruebas correctas"),
    ...host.shell(null, rootWatch),
    ...host.shell(lead, leadBuild),
    host.shellResult(lead, leadBuild, "Código de salida 1", true),
    ...host.shell(team[1], devServer),
    ...host.shell(detail, unitTests),
    ...host.shell(team[3], lint),
    host.shellResult(team[3], lint, "Sin avisos"),
    ...host.finishAgent(team[2], "Revisión terminada."),
    ...host.finishAgent(check, "Detalle revisado."),
    ...host.finishAgent(team[5], "Exploración terminada."),
    ...host.awaitWorkers(),
    host.say("Equipo en marcha."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await startRun(page, app, "Reparte el equipo.");

  const tree = runTree(page);
  const root = agentNode(page, "Orquestador");
  const leader = agentById(page, lead);
  const nested = agentById(page, detail);
  const worker = tree.locator('[data-node-id^="launch:"]');
  const cards = tree.locator(
    '[aria-level="2"]:is([data-node-id^="task:"], [data-node-id^="launch:"])',
  );
  await expect(cards).toHaveCount(8);
  await expect(header(agentById(page, team[5]))).toContainText("Completado");
  await expect(header(agentById(page, check))).toContainText("Completado");
  await expect(header(worker)).toContainText("Completado", { timeout: 20_000 });
  await expect(worker.locator("details")).not.toHaveAttribute("open");
  await expect(worker.locator("summary")).toHaveText("Informe");
  await expect(consoleNode(page, "Pruebas unitarias")).toBeVisible();
  await expect(tree.getByRole("treeitem")).toHaveCount(14);
  await expect(tree.getByRole("log")).toHaveCount(0);
  await expect(consoleNode(page, "Pruebas del orquestador")).toHaveCount(0);
  await expect(consoleNode(page, "Compilación del líder")).toHaveCount(0);
  await expect(consoleNode(page, "Revisión de estilo")).toHaveCount(0);
  await expect(nested).toHaveAttribute("aria-level", "3");
  await expect(agentById(page, check)).toHaveAttribute("aria-level", "3");
  for (const agent of [...team, detail, check]) {
    const card = agentById(page, agent);
    await expect(card).toContainText(`Fase${PHASES[agent.type]}`);
    await expect(card).toContainText(
      `Archivos asignados${planTask(agent).files.join(", ")}`,
    );
  }
  await expect(filter(root, SHOW_COMPLETED)).toHaveAccessibleName(
    "Mostrar completadas (2)",
  );
  await expect(filter(leader, SHOW_COMPLETED)).not.toBeChecked();
  await expect(filter(agentById(page, team[1]), SHOW_COMPLETED)).toHaveCount(0);
  await expect(filter(root, SHOW_TRANSCRIPT)).toHaveCount(0);
  await expect(
    tree.getByRole("checkbox", { name: SHOW_TRANSCRIPT }),
  ).toHaveCount(10);

  for (const [width, height] of [
    [2560, 1440],
    [1440, 2560],
  ] as const) {
    await page.setViewportSize({ width, height });
    await expect.poll(() => overflow(tree)).toEqual(FITS);
    await expect.poll(() => overflow(page.locator("main"))).toEqual(FITS);
    const first = (await header(cards.first()).boundingBox())!;
    const second = (await header(cards.nth(1)).boundingBox())!;
    const last = (await header(cards.last()).boundingBox())!;
    const parent = (await header(leader).boundingBox())!;
    const child = (await header(nested).boundingBox())!;
    expect(Math.abs(first.y - second.y)).toBeLessThan(1);
    expect(second.x).toBeGreaterThanOrEqual(first.x + first.width);
    expect(last.y).toBeGreaterThan(first.y + first.height);
    expect(child.y).toBeGreaterThan(parent.y + parent.height);
    expect(child.x).toBeGreaterThan(parent.x);
    await capture(page, `arbol-equipo-${width}x${height}`);
  }

  await page.setViewportSize({ width: 1440, height: 900 });
  await expect.poll(async () => (await overflow(tree)).horizontal).toBe(false);

  await root.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(root).toHaveAccessibleName(/contenido plegado$/);
  await expect(consoleNode(page, "Vigilancia del orquestador")).toHaveCount(0);
  for (const agent of [...team, detail, check]) {
    await expect(agentById(page, agent)).toBeVisible();
  }
  await expect(consoleNode(page, "Pruebas unitarias")).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await expect(cards.first()).toBeFocused();
  await leader.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(leader).toHaveAccessibleName(/contenido plegado$/);
  await expect(nested).toBeVisible();
  await expect(consoleNode(page, "Pruebas unitarias")).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await header(root).locator('[aria-hidden="true"]').first().click();
  await expect(root).not.toHaveAccessibleName(/contenido plegado$/);
  await expect(consoleNode(page, "Vigilancia del orquestador")).toBeVisible();

  await filter(root, SHOW_COMPLETED).check();
  await expect(consoleNode(page, "Pruebas del orquestador")).toContainText(
    "Completado",
  );
  await expect(consoleNode(page, "Compilación del líder")).toHaveCount(0);
  await filter(leader, SHOW_COMPLETED).check();
  await expect(consoleNode(page, "Compilación del líder")).toContainText(
    "Fallido",
  );
  await filter(root, SHOW_COMPLETED).uncheck();
  await expect(consoleNode(page, "Pruebas del orquestador")).toHaveCount(0);
  await expect(consoleNode(page, "Compilación del líder")).toBeVisible();
  await expect(filter(leader, SHOW_COMPLETED)).toBeChecked();

  const transcript = tree.getByRole("log", {
    name: "Transcripción: Implementación",
  });
  await filter(nested, SHOW_TRANSCRIPT).check();
  await expect(transcript).toHaveCount(1);
  await expect(transcript).toContainText("Avance de detalle-a.");
  await expect(filter(leader, SHOW_TRANSCRIPT)).not.toBeChecked();
  await filter(nested, SHOW_TRANSCRIPT).focus();
  await page.keyboard.press("ArrowUp");
  await expect(filter(nested, SHOW_TRANSCRIPT)).toBeFocused();
  await page.keyboard.press("Space");
  await expect(transcript).toHaveCount(0);
  await expect(filter(nested, SHOW_TRANSCRIPT)).not.toBeChecked();
});
