import { host } from "../../fixtures/fakeHost";
import { conversation, expect, startRun, test } from "../../fixtures/hosted";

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
  const chat = page.getByRole("region", {
    name: "Conversación con el orquestador",
  });

  await expect(link("Conversación")).toHaveAttribute("aria-current", "page");
  await startRun(page, app, "Empieza.");
  await expect(conversation(page)).toContainText("Respuesta inicial.");
  const message = page.getByLabel("Mensaje para el orquestador");
  await message.fill("Sigue.");

  await link("Proveedores").focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#proveedores$/);
  await expect(link("Proveedores")).toHaveAttribute("aria-current", "page");
  await expect(link("Conversación")).not.toHaveAttribute("aria-current");
  await expect(chat).toBeHidden();
  await expect(page.getByRole("region", { name: "Proveedores" })).toBeVisible();

  await link("Conversación").click();
  await expect(message).toHaveValue("Sigue.");
  await page.getByRole("button", { name: "Enviar" }).click();
  await link("Histórico").click();
  await expect(page.getByRole("region", { name: "Histórico" })).toBeVisible();
  await expect(conversation(page)).toBeHidden();
  await link("Conversación").click();
  await expect(conversation(page)).toContainText(
    "Respuesta mientras miras otra sección.",
  );

  await link("Datos").click();
  await page.reload();
  await expect(link("Datos")).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("region", { name: "Datos" })).toBeVisible();
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
});
