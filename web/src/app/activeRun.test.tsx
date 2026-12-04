import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { ActiveRun, Project } from "../api/types";
import { DataPanel } from "../features/data/DataPanel";
import { RecentProjects } from "../features/projects/ProjectsPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { AppContext } from "./AppContext";
import { appContextStub } from "./appContextStub";
import { initialAppState, projectRun } from "./runState";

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
  it.each(["running", "paused"] as const)(
    "warns providers and data while a run is %s",
    (state) => {
      const html = panels([{ ...activeRun, state }]);
      expect(html).toContain(
        "el cambio solo afecta a las próximas selecciones",
      );
      expect(html).toContain("puedes revisar un archivo, pero no");
    },
  );

  it("hides every active run notice when the server reports none", () => {
    expect(panels([])).not.toContain("ejecuciones activas");
  });
});

describe("sidebar recent projects", () => {
  const project: Project = {
    id: activeRun.projectId,
    path: "C:\\proyecto",
    lastOpenedAt: "2026-12-02T18:00:00Z",
  };

  it.each([
    ["running", "En curso"],
    ["paused", "En pausa"],
    ["completed", null],
  ] as const)("shows the expected activity for %s", (runState, label) => {
    const projection = projectRun(
      {
        run: {
          id: activeRun.runId,
          projectId: project.id,
          state: runState,
          startedAt: project.lastOpenedAt,
          endedAt: null,
          hostSessionId: null,
          resumeCommand: null,
        },
        workers: [],
        interactions: [],
        cursor: 0,
      },
      [],
    );
    const state = {
      ...initialAppState,
      activeProject: project,
      runs: {
        [project.id]: {
          runId: activeRun.runId,
          connection: "open" as const,
          projection,
        },
      },
    };
    const html = renderToStaticMarkup(
      <AppContext value={appContextStub({ state })}>
        <RecentProjects
          projects={[project]}
          opening={false}
          openProject={() => undefined}
        />
      </AppContext>,
    );
    expect(html).toContain("<span>Abierto</span>");
    expect(html.match(/<span>(En curso|En pausa)<\/span>/)?.[1] ?? null).toBe(
      label,
    );
  });
});
