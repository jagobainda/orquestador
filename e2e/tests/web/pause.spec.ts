import { controlReply, host, readHostLog } from "../../fixtures/fakeHost";
import {
  capture,
  conversation,
  expect,
  openConversation,
  runTree,
  startRun,
  test,
} from "../../fixtures/hosted";

const PAUSE_REASON =
  "Orquestador en pausa: no ejecutes herramientas ni lances trabajadores hasta que el usuario lo reanude.";
const RESUME_MESSAGE = "Reanudado por el usuario: continúa donde lo dejaste.";
const DENIED = {
  hookSpecificOutput: {
    hookEventName: "PreToolUse",
    permissionDecision: "deny",
    permissionDecisionReason: PAUSE_REASON,
  },
};

test("pauses from the dialog, denies new workers, resumes and stops while paused", async ({
  page,
  app,
}) => {
  const paused = app.gate("pausado");
  const resumed = app.gate("reanudado");
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Preparo el trabajo."),
    ...host.hook("hook-libre", "Read", { file_path: "plan.md" }),
    ...host.turnEnd(),
    paused.step,
    ...host.hook("hook-agente", "Agent", {
      description: "[T9-extra] Explora más",
      prompt: "Explora más",
      subagent_type: "general-purpose",
    }),
    ...host.hook("hook-lanzar", "Bash", {
      command: "orq lanzar --proveedor sim --modelo a --brief brief.md",
    }),
    ...host.reply("Sigo tras la pausa."),
    resumed.step,
    ...host.turnEnd(),
    ...host.stayOpen(),
  ]);
  await startRun(page, app, "Prepara el trabajo.");

  const sidebar = page.getByRole("button", { name: app.projectDir });
  const root = runTree(page).getByRole("treeitem", { name: /^Orquestador/ });
  const dialog = await openConversation(page);
  const status = dialog.getByRole("status").filter({ hasText: "Ejecución:" });
  const message = dialog.getByRole("textbox", {
    name: "Mensaje para el orquestador",
  });
  const pause = dialog.getByRole("button", { name: "Pausar orquestador" });
  const resume = dialog.getByRole("button", { name: "Reanudar orquestador" });
  const stop = dialog.getByRole("button", { name: "Detener orquestador" });
  const close = dialog.getByRole("button", { name: "Cerrar" });
  const systemMessages = conversation(page)
    .getByRole("listitem")
    .filter({ hasText: /^Sistema/ });
  const hostReply = (id: string) => controlReply(readHostLog(app.logPath), id);

  await expect(status).toHaveText("Ejecución: Esperando tu mensaje");
  await expect(message).toBeEnabled();
  expect(hostReply("hook-libre")).toEqual({});
  await expect(resume).toHaveCount(0);

  await pause.click();
  await expect(status).toHaveText("Ejecución: En pausa");
  await expect(resume).toBeVisible();
  await expect(pause).toHaveCount(0);
  await expect(stop).toBeVisible();
  await expect(message).toBeDisabled();
  await expect(dialog).toContainText("Reanuda el orquestador para escribir.");
  await expect(systemMessages).toHaveText([
    "SistemaSkill orquestador cargada.",
    "SistemaOrquestador en pausa.",
  ]);
  await capture(page, "pausa-dialogo");

  paused.open();
  await expect.poll(() => hostReply("hook-lanzar")).toEqual(DENIED);
  expect(hostReply("hook-agente")).toEqual(DENIED);
  await close.click();
  await expect(sidebar).toContainText("En pausa");
  await expect(sidebar).not.toContainText("En curso");
  await expect(root).toContainText("En pausa");
  await expect(runTree(page).getByRole("treeitem")).toHaveCount(1);
  await capture(page, "pausa-barra-lateral");

  await openConversation(page);
  await resume.click();
  await expect(status).toHaveText("Ejecución: En curso");
  await expect(conversation(page)).toContainText("Sigo tras la pausa.");
  await expect(message).toBeEnabled();
  await expect(pause).toBeVisible();
  await expect(systemMessages).toHaveText([
    "SistemaSkill orquestador cargada.",
    "SistemaOrquestador en pausa.",
    "SistemaOrquestador reanudado.",
  ]);
  await expect(conversation(page)).not.toContainText(RESUME_MESSAGE);
  const sent = readHostLog(app.logPath)
    .filter((line) => line.type === "user")
    .map((line) => line.message?.content);
  expect(sent).toEqual(["/orquestador Prepara el trabajo.", RESUME_MESSAGE]);
  await close.click();
  await expect(sidebar).toContainText("En curso");
  await expect(runTree(page).getByRole("treeitem")).toHaveCount(1);

  resumed.open();
  await openConversation(page);
  await expect(status).toHaveText("Ejecución: Esperando tu mensaje");
  await pause.click();
  await expect(status).toHaveText("Ejecución: En pausa");
  await stop.click();
  await dialog.getByRole("button", { name: "Sí, detener" }).click();
  await expect(status).toHaveText("Ejecución: Cancelada", { timeout: 20_000 });
  await expect(resume).toHaveCount(0);
  await expect(stop).toHaveCount(0);
  await close.click();
  await expect(sidebar).not.toContainText("En pausa");
  await expect(sidebar).not.toContainText("En curso");
});
