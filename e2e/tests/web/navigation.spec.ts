import { host } from "../../fixtures/fakeHost";
import {
  chatDialog,
  conversation,
  expect,
  openConversation,
  orchestratorButton,
  runTree,
  startRun,
  test,
} from "../../fixtures/hosted";

test("moves between sections from the sidebar without losing the live run", async ({
  page,
  app,
}) => {
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Respuesta inicial."),
    ...host.turnEnd(),
    ...host.followUp("Respuesta mientras miras otra sección."),
    ...host.stayOpen(),
  ]);
  const sections = page.getByRole("navigation", { name: "Secciones" });
  const link = (name: string) => sections.getByRole("link", { name });

  await expect(link("Conversación")).toHaveAttribute("aria-current", "page");
  await startRun(page, app, "Empieza.");
  let dialog = await openConversation(page);
  await expect(conversation(page)).toContainText("Respuesta inicial.");
  const message = dialog.getByRole("textbox", {
    name: "Mensaje para el orquestador",
  });
  await message.fill("Sigue.");
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await expect(orchestratorButton(page)).toBeFocused();

  await link("Proveedores").focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#proveedores$/);
  await expect(link("Proveedores")).toHaveAttribute("aria-current", "page");
  await expect(link("Conversación")).not.toHaveAttribute("aria-current");
  await expect(runTree(page)).toBeHidden();
  await expect(page.getByRole("region", { name: "Proveedores" })).toBeVisible();

  await link("Conversación").click();
  await expect(runTree(page)).toBeVisible();
  dialog = await openConversation(page);
  await expect(message).toHaveValue("Sigue.");
  await dialog.getByRole("button", { name: "Enviar" }).click();
  await dialog.getByRole("button", { name: "Cerrar" }).click();
  await link("Histórico").click();
  await expect(page.getByRole("region", { name: "Histórico" })).toBeVisible();
  await expect(runTree(page)).toBeHidden();
  await link("Conversación").click();
  await openConversation(page);
  await expect(conversation(page)).toContainText(
    "Respuesta mientras miras otra sección.",
  );
  await page.evaluate(() => {
    window.location.hash = "#proveedores";
  });
  await expect(chatDialog(page)).toHaveCount(0);
  await link("Conversación").click();
  await expect(runTree(page)).toBeVisible();
  await expect(chatDialog(page)).toHaveCount(0);

  await link("Datos").click();
  await page.reload();
  await expect(link("Datos")).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("region", { name: "Datos" })).toBeVisible();
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
});
