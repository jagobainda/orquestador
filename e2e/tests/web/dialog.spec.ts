import {
  controlReply,
  host,
  readHostLog,
  subagent,
  type AskedQuestion,
} from "../../fixtures/fakeHost";
import {
  capture,
  chatDialog,
  conversation,
  expect,
  orchestratorButton,
  runTree,
  startRun,
  test,
} from "../../fixtures/hosted";

const QUESTION: AskedQuestion[] = [
  {
    question: "¿Qué color prefieres?",
    header: "Color",
    options: [
      { label: "Azul", description: "Frío" },
      { label: "Rojo", description: "Cálido" },
    ],
    multiSelect: false,
  },
];

test("opens the conversation pop-up on demand and by itself for a question, without permission cards for tools", async ({
  page,
  app,
}) => {
  const helper = subagent("ayudante", "implementacion");
  const asking = app.gate("preguntar");
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Preparo los archivos."),
    ...host.useTool(null, "toolu_notas", "Write", {
      file_path: "notas.md",
      content: "Notas",
    }),
    ...host.startAgent(helper, "Escribe y comprueba"),
    ...host.useTool(helper, "toolu_saludo", "Bash", {
      command: "echo hola",
      description: "Saluda",
    }),
    ...host.useTool(helper, "toolu_informe", "Write", {
      file_path: "informe.md",
      content: "Informe",
    }),
    ...host.finishAgent(helper, "Archivos listos."),
    asking.step,
    ...host.ask("pregunta-color", QUESTION),
    host.say("Continúo con Azul."),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await startRun(page, app, "Prepara los archivos.");

  const button = orchestratorButton(page);
  const dialog = chatDialog(page);
  const cards = dialog
    .getByRole("region", { name: "Preguntas y permisos" })
    .getByRole("article");
  await runTree(page)
    .locator('[data-node-id="task:ayudante"]')
    .getByRole("checkbox", { name: "Mostrar completadas (1)" })
    .check();
  await expect(
    runTree(page)
      .getByRole("treeitem", { name: /^Consola/ })
      .filter({ hasText: "Saluda" }),
  ).toContainText("Completado");
  await expect(dialog).toHaveCount(0);

  await button.click();
  await expect(dialog).toBeVisible();
  await expect(conversation(page)).toContainText("Preparo los archivos.");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(button).toBeFocused();

  await button.click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(button).toBeFocused();

  asking.open();
  await expect(dialog).toBeVisible();
  await expect(button).toHaveText("Orquestador 1 pendiente");
  const open = cards.filter({ hasText: "Pendiente de tu respuesta" });
  await expect(open.getByRole("heading")).toHaveText(
    "Pregunta del orquestador",
  );
  await expect(open).toBeFocused();
  await expect(open).toBeInViewport();
  await capture(page, "popup-pregunta");
  await open
    .getByRole("group", { name: "Color" })
    .getByRole("radio", { name: "Azul" })
    .check();
  await open.getByRole("button", { name: "Responder" }).click();

  await expect(conversation(page)).toContainText("Continúo con Azul.");
  await expect(cards).toHaveCount(1);
  await expect(cards.filter({ hasText: "Solicitud de permiso" })).toHaveCount(
    0,
  );
  await page.keyboard.press("Escape");
  await expect(button).toHaveText("Orquestador");
  await expect(button).toBeFocused();

  const log = readHostLog(app.logPath);
  expect(
    log
      .filter((line) => line.type === "control_response")
      .map((line) => line.response?.request_id),
  ).toEqual(["pregunta-color"]);
  expect(controlReply(log, "pregunta-color")).toMatchObject({
    behavior: "allow",
    updatedInput: { answers: { "¿Qué color prefieres?": "Azul" } },
  });
});
