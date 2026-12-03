import { host, readHostLog } from "../../fixtures/fakeHost";
import {
  capture,
  conversation,
  expect,
  openConversation,
  startRun,
  test,
} from "../../fixtures/hosted";

const DEGRADED =
  "El modo sin confirmaciones está deshabilitado por una política de Claude Code; esta sesión pedirá permisos.";

test("chats with the hosted orchestrator over the live socket under the CSP", async ({
  page,
  app,
}) => {
  const violations: string[] = [];
  page.on("console", (message) => {
    if (message.text().includes("Content Security Policy")) {
      violations.push(message.text());
    }
  });
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Inicio el trabajo y **reviso** el plan."),
    ...host.turnEnd(),
    ...host.followUp("Todo en orden."),
    ...host.stayOpen(),
  ]);

  await startRun(page, app, "Revisa el plan.");
  const dialog = await openConversation(page);
  const messages = conversation(page).getByRole("listitem");
  await expect(messages).toHaveText([
    "TúRevisa el plan.",
    "SistemaSkill orquestador cargada.",
    "OrquestadorInicio el trabajo y reviso el plan.",
  ]);
  await expect(conversation(page).getByText("reviso")).toHaveRole("strong");
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
  await expect(
    dialog.getByRole("status").filter({ hasText: "Ejecución:" }),
  ).toHaveText("Ejecución: Esperando tu mensaje");

  const message = dialog.getByRole("textbox", {
    name: "Mensaje para el orquestador",
  });
  await message.fill("¿Cuál es el estado?");
  await dialog.getByRole("button", { name: "Enviar" }).click();
  await expect(messages).toHaveText([
    "TúRevisa el plan.",
    "SistemaSkill orquestador cargada.",
    "OrquestadorInicio el trabajo y reviso el plan.",
    "Tú¿Cuál es el estado?",
    "OrquestadorTodo en orden.",
  ]);
  await expect(message).toHaveValue("");
  await expect(conversation(page)).not.toContainText(DEGRADED);
  await capture(page, "chat");

  const sent = readHostLog(app.logPath)
    .filter((line) => line.type === "user")
    .map((line) => line.message?.content);
  expect(sent).toEqual(["/orquestador Revisa el plan.", "¿Cuál es el estado?"]);
  expect(violations).toEqual([]);
});

test("warns once in the conversation when Claude Code keeps asking for permissions", async ({
  page,
  app,
}) => {
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Empiezo con permisos.", "default"),
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);

  await startRun(page, app, "Empieza.");
  await openConversation(page);
  const messages = conversation(page).getByRole("listitem");
  await expect(messages).toHaveText([
    "TúEmpieza.",
    `Sistema${DEGRADED}`,
    "SistemaSkill orquestador cargada.",
    "OrquestadorEmpiezo con permisos.",
  ]);
});
