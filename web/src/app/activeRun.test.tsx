import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { ActiveRun } from "../api/types";
import { DataPanel } from "../features/data/DataPanel";
import { RunControls } from "../features/projects/RunControls";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { AppContext } from "./AppContext";
import { appContextStub } from "./appContextStub";

const activeRun: ActiveRun = {
  runId: "11111111-1111-4111-8111-111111111111",
  projectId: "44444444-4444-4444-8444-444444444444",
  state: "running",
  pendingInteractions: 1,
};

const panels = (value: ActiveRun | null) =>
  renderToStaticMarkup(
    <AppContext value={appContextStub({ activeRun: value })}>
      <RunControls
        project={{
          id: "55555555-5555-4555-8555-555555555555",
          path: "C:\\proyecto",
          lastOpenedAt: "2026-12-02T18:00:00Z",
        }}
      />
      <ProvidersPanel />
      <DataPanel />
    </AppContext>,
  );

describe("shared active run", () => {
  it("shows the same active run in projects, providers and data", () => {
    const html = panels(activeRun);
    expect(html).toContain(
      "Ya hay una ejecución activa (En curso, 1 solicitud pendiente)",
    );
    expect(html).toContain("el cambio solo afecta a las próximas selecciones");
    expect(html).toContain("puedes revisar un archivo, pero no");
  });

  it("hides every active run notice when the server reports none", () => {
    expect(panels(null)).not.toContain("ejecución activa");
  });
});
