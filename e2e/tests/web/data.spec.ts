import { readFileSync } from "node:fs";

import { capture, expect, test } from "../../fixtures/hosted";

test("exports the portable data and imports it back after a preview", async ({
  page,
  app,
}) => {
  const show = (section: string) =>
    page.getByRole("link", { name: section }).click();
  const panel = page.getByRole("region", { name: "Datos" });
  const toggle = page
    .getByRole("region", { name: "Proveedores" })
    .getByRole("switch", { name: "Simulado", exact: true });

  await show("Datos");
  const download = page.waitForEvent("download");
  await panel.getByRole("button", { name: "Exportar datos" }).click();
  const archive = await download;
  expect(archive.suggestedFilename()).toMatch(
    /^orquestador-datos-\d{4}-\d{2}-\d{2}\.zip$/,
  );
  const archivePath = test.info().outputPath(archive.suggestedFilename());
  await archive.saveAs(archivePath);
  expect(readFileSync(archivePath).subarray(0, 2).toString()).toBe("PK");

  await show("Proveedores");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await show("Datos");

  const file = panel.getByLabel("Archivo ZIP");
  await file.setInputFiles({
    name: "roto.zip",
    mimeType: "application/zip",
    buffer: Buffer.from("esto no es un zip"),
  });
  await expect(panel.getByRole("alert")).not.toBeEmpty();

  await file.setInputFiles(archivePath);
  await expect(panel).toContainText(
    `Vista previa de «${archive.suggestedFilename()}»`,
  );
  await expect(panel).toContainText(
    "Sustituirá la configuración y el histórico actuales.",
  );
  await expect(panel).toContainText("Esquema del histórico: versión 3.");
  await capture(page, "datos");
  await panel.getByRole("button", { name: "Confirmar importación" }).click();
  await expect(panel.getByRole("status")).toHaveText(
    "Datos importados. Los anteriores se han guardado en una copia de seguridad.",
  );
  await show("Proveedores");
  await expect(toggle).toHaveAttribute("aria-checked", "true");
});
