import { join } from "node:path";

import { capture, expect, openProject, test } from "../../fixtures/hosted";

test("opens a valid project folder, rejects invalid ones and keeps the recent list", async ({
  page,
  app,
}) => {
  const projects = page.getByRole("region", { name: "Proyecto" });
  const path = projects.getByLabel("Carpeta del proyecto");
  const open = page.getByRole("button", { name: "Abrir", exact: true });
  for (const invalid of [
    join(app.projectDir, "no-existe"),
    "relativa\\carpeta",
    "\\\\servidor\\recurso",
  ]) {
    await path.fill(invalid);
    await open.click();
    await expect(projects.getByRole("alert")).not.toBeEmpty();
    await expect(path).toHaveAttribute("aria-invalid", "true");
  }
  await expect(page.getByRole("heading", { name: "Recientes" })).toHaveCount(0);

  await openProject(page, app.projectDir);
  await expect(path).toHaveValue("");
  await expect(path).toHaveAttribute("aria-invalid", "false");
  await expect(
    page.getByRole("button", { name: app.projectDir }),
  ).toContainText("Abierto");
  await expect(
    page.getByRole("button", { name: "Iniciar orquestador" }),
  ).toBeDisabled();
  await capture(page, "proyectos");

  await page.reload();
  await expect(page.getByRole("heading", { name: "Recientes" })).toBeVisible();
  await expect(
    page.getByRole("button", { name: app.projectDir }),
  ).toBeVisible();
});
