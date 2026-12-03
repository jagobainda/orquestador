import { readFileSync } from "node:fs";
import { join } from "node:path";

import { capture, expect, runOrq, test } from "../../fixtures/hosted";

function simulatedEnabled(dataDir: string): boolean {
  const configuration = JSON.parse(
    readFileSync(join(dataDir, "proveedores.json"), "utf8"),
  ) as { proveedores: { id: string; habilitado: boolean }[] };
  return configuration.proveedores.find((provider) => provider.id === "sim")!
    .habilitado;
}

test("toggles a provider with its revision and recovers from a concurrent change", async ({
  page,
  app,
}) => {
  await page.getByRole("link", { name: "Proveedores" }).click();
  const panel = page.getByRole("region", { name: "Proveedores" });
  const toggle = page.getByRole("switch", { name: "Simulado", exact: true });
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await capture(page, "proveedores");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(
    panel.getByRole("listitem").filter({ has: toggle }),
  ).toContainText("Desactivado");
  expect(simulatedEnabled(app.dataDir)).toBe(false);
  await page.reload();
  await expect(toggle).toHaveAttribute("aria-checked", "false");

  runOrq(app, ["proveedor", "activar", "sim"]);
  await toggle.click();
  await expect(panel.getByRole("alert")).toHaveText(
    "La configuración ha cambiado en otro lugar. Se ha recargado la lista; revisa el estado y vuelve a intentarlo.",
  );
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  expect(simulatedEnabled(app.dataDir)).toBe(true);

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(panel.getByRole("alert")).toHaveCount(0);
  expect(simulatedEnabled(app.dataDir)).toBe(false);
});
