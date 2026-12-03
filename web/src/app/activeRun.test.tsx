import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { ActiveRun } from "../api/types";
import { DataPanel } from "../features/data/DataPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { AppContext } from "./AppContext";
import { appContextStub } from "./appContextStub";

const activeRun: ActiveRun = {
  runId: "11111111-1111-4111-8111-111111111111",
  projectId: "44444444-4444-4444-8444-444444444444",
  state: "running",
  pendingInteractions: 1,
};

const panels = (activeRuns: ActiveRun[]) =>
  renderToStaticMarkup(
    <AppContext value={appContextStub({ activeRuns })}>
      <ProvidersPanel />
      <DataPanel />
    </AppContext>,
  );

describe("shared active runs", () => {
  it("warns providers and data while any project has an active run", () => {
    const html = panels([activeRun]);
    expect(html).toContain("el cambio solo afecta a las próximas selecciones");
    expect(html).toContain("puedes revisar un archivo, pero no");
  });

  it("hides every active run notice when the server reports none", () => {
    expect(panels([])).not.toContain("ejecuciones activas");
  });
});
