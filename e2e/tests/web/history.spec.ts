import { capture, expect, runOrq, test, type App } from "../../fixtures/hosted";

function recordTask(app: App, task: string, role: string): void {
  const record = (kind: string, data: object) =>
    runOrq(app, ["registrar", kind, "--datos", JSON.stringify(data)]) as {
      asignacion_id?: number;
    };
  record("tarea", {
    ejecucion_id: "E1",
    id: task,
    rol: role,
    categorias: [role],
    complejidad: 2,
    criticidad: "media",
  });
  const { asignacion_id } = record("asignacion", {
    ejecucion_id: "E1",
    tarea_id: task,
    proveedor: "sim",
    modelo: "a",
    adaptador: "simulado",
  });
  record("cierre", {
    asignacion_id,
    estado: "terminado",
    codigo_salida: 0,
    duracion_s: 12,
    evidencias: [`${task}.informe.md`],
    metricas: {
      cuota: [{ presupuesto: "sim-plan", delta_pct: 1, observado: false }],
    },
  });
  record("evaluacion", {
    asignacion_id,
    fuente: "objetiva",
    confianza: 0.9,
    resultado: "exito",
    calidad: 0.9,
    pruebas_ok: 4,
    pruebas_fallidas: 0,
  });
}

test("shows the read-only history statistics and filters them", async ({
  page,
  app,
}) => {
  await page.getByRole("link", { name: "Histórico" }).click();
  const panel = page.getByRole("region", { name: "Histórico" });
  await expect(panel).toContainText("No hay estadísticas que coincidan.");

  runOrq(app, [
    "registrar",
    "ejecucion",
    "--datos",
    JSON.stringify({
      id: "E1",
      orquestador_proveedor: "sim",
      orquestador_modelo: "a",
    }),
  ]);
  recordTask(app, "T1", "implementacion");
  recordTask(app, "T2", "revision");
  await panel.getByRole("button", { name: "Actualizar" }).click();

  const rows = panel
    .getByRole("region", {
      name: "Estadísticas por proveedor, modelo y categoría",
    })
    .getByRole("row");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(1)).toContainText("sim");
  await capture(page, "historico");

  await panel.getByLabel("Categoría", { exact: true }).selectOption("revision");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(1)).toContainText("revision");
  await expect(rows.nth(1)).not.toContainText("implementacion");
  await expect(panel.locator("input, textarea")).toHaveCount(0);
});
