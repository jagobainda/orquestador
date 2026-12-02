import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { AppContext } from "../../app/AppContext";
import { initialAppState } from "../../app/runState";
import { DataPanel, ImportStatus } from "./DataPanel";
import type { ImportFlow } from "./importFlow";

const preview = {
  importId: "55555555-5555-4555-8555-555555555555",
  willReplace: true,
  sqliteUserVersion: 3,
};

const status = (flow: ImportFlow, blocked = false) =>
  renderToStaticMarkup(
    <ImportStatus
      flow={flow}
      blocked={blocked}
      onConfirm={() => {}}
      onCancel={() => {}}
    />,
  );

describe("DataPanel", () => {
  it("renders export and a labelled ZIP picker", () => {
    const html = renderToStaticMarkup(
      <AppContext
        value={{
          state: initialAppState,
          selectProject: () => undefined,
          openRun: () => undefined,
          notifyError: () => undefined,
        }}
      >
        <DataPanel />
      </AppContext>,
    );
    expect(html).toContain("Exportar datos");
    expect(html).toMatch(
      /<label for="([^"]+)"[^>]*>Archivo ZIP<\/label>.*id="\1"/s,
    );
    expect(html).toContain('type="file"');
    expect(html).toContain('accept=".zip,application/zip"');
    expect(html).not.toContain("Confirmar importación");
  });

  it("asks for confirmation after the preview", () => {
    const html = status({
      step: "ready",
      fileName: "datos.zip",
      preview,
      error: null,
    });
    expect(html).toContain("Vista previa de «datos.zip»");
    expect(html).toContain("Sustituirá la configuración y el histórico");
    expect(html).toContain("versión 3");
    expect(html).toContain("10 minutos");
    expect(html).toContain("Confirmar importación");
    expect(html).toContain("Cancelar");
    expect(html).not.toMatch(/<button[^>]*disabled=""/);
  });

  it("blocks confirmation while a run is active and shows the error", () => {
    const html = status(
      {
        step: "ready",
        fileName: "datos.zip",
        preview: { ...preview, willReplace: false },
        error: "Hay una ejecución activa.",
      },
      true,
    );
    expect(html).toContain("No hay datos actuales que sustituir.");
    expect(html).toContain('role="alert"');
    expect(html.match(/<button[^>]*disabled=""/g)).toHaveLength(1);
  });

  it("disables both actions while committing", () => {
    const html = status({
      step: "committing",
      fileName: "datos.zip",
      preview,
      error: null,
    });
    expect(html).toContain("Importando…");
    expect(html.match(/<button[^>]*disabled=""/g)).toHaveLength(2);
  });

  it("announces progress, success and errors", () => {
    expect(status({ step: "previewing", fileName: "datos.zip" })).toContain(
      "Revisando «datos.zip»…",
    );
    expect(status({ step: "done" })).toContain("Datos importados.");
    expect(status({ step: "idle", error: "Mal." })).toContain('role="alert"');
    expect(status({ step: "idle", error: null })).toBe("");
  });
});
