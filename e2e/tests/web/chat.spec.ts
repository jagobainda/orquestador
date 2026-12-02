import { host, readHostLog } from "../../fixtures/fakeHost";
import {
  capture,
  conversation,
  expect,
  startRun,
  test,
} from "../../fixtures/hosted";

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
  const messages = conversation(page).getByRole("listitem");
  await expect(messages).toHaveText([
    "TúRevisa el plan.",
    "SistemaSkill orquestador cargada.",
    "OrquestadorInicio el trabajo y reviso el plan.",
  ]);
  await expect(conversation(page).getByText("reviso")).toHaveRole("strong");
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
  await expect(
    page.getByRole("status").filter({ hasText: "Ejecución:" }),
  ).toHaveText("Ejecución: Esperando tu mensaje");

  await page
    .getByLabel("Mensaje para el orquestador")
    .fill("¿Cuál es el estado?");
  await page.getByRole("button", { name: "Enviar" }).click();
  await expect(messages).toHaveText([
    "TúRevisa el plan.",
    "SistemaSkill orquestador cargada.",
    "OrquestadorInicio el trabajo y reviso el plan.",
    "Tú¿Cuál es el estado?",
    "OrquestadorTodo en orden.",
  ]);
  await expect(page.getByLabel("Mensaje para el orquestador")).toHaveValue("");
  await capture(page, "chat");

  const sent = readHostLog(app.logPath)
    .filter((line) => line.type === "user")
    .map((line) => line.message?.content);
  expect(sent).toEqual(["/orquestador Revisa el plan.", "¿Cuál es el estado?"]);
  expect(violations).toEqual([]);
});
