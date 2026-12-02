import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { Event, EventBody, Provider, Worker } from "../../api/types";
import { AppContext } from "../../app/AppContext";
import { appContextStub } from "../../app/appContextStub";
import { initialAppState, type RunProjection } from "../../app/runState";
import { ViewerPanel } from "./ViewerPanel";
import { WorkerView } from "./WorkerView";

const RUN_ID = "11111111-1111-4111-8111-111111111111";

const INPUT_CONTROLS = /<(textarea|input|button|select|form)\b|contenteditable/;

const worker = (
  id: string,
  parentId: string | null,
  overrides: Partial<Worker> = {},
): Worker => ({
  id,
  parentId,
  phase: null,
  role: null,
  provider: "example",
  model: null,
  effort: null,
  selectionReason: null,
  state: "running",
  startedAt: "2026-12-02T18:00:00Z",
  durationMs: null,
  exitCode: null,
  assignedFiles: [],
  report: null,
  ...overrides,
});

const event = (id: string, agentId: string, body: EventBody): Event => ({
  id,
  runId: RUN_ID,
  agentId,
  parentAgentId: null,
  role: null,
  provider: "example",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider",
  ...body,
});

const explorer = worker("task:a", "root", {
  phase: "exploración",
  role: "exploration",
  model: "model-1",
  effort: "high",
  selectionReason: "Calidad demostrada",
  state: "failed",
  durationMs: 185_000,
  exitCode: 1,
  assignedFiles: ["src/example.rs"],
  report: "Informe **final**",
});

const workers = [
  worker("root", null, { role: "orchestrator", durationMs: 1000 }),
  explorer,
  worker("launch:b", "task:a", {
    role: "implementation",
    state: "completed",
    durationMs: 2000,
  }),
];

const transcript = [
  event("m1", "root", {
    kind: "message",
    content: {
      speaker: "assistant",
      text: "Hola **raíz**",
      provisional: false,
    },
  }),
  event("m2", "task:a", {
    kind: "message",
    content: {
      speaker: "assistant",
      text: "Reviso _datos_",
      provisional: true,
    },
  }),
  event("u1", "task:a", {
    kind: "tool_use",
    content: {
      callId: "call_1",
      name: "Bash",
      inputSummary: '{"command":"<b>ls</b>"}\nsegunda línea',
    },
  }),
  event("t1", "task:a", {
    kind: "tool_result",
    content: { callId: "call_1", output: "permiso denegado", isError: true },
  }),
  event("r1", "task:a", {
    kind: "result",
    content: {
      scope: "worker",
      outcome: "failed",
      summary: "Sin acceso",
      exitCode: 1,
    },
  }),
];

const renderPanel = (
  projectionWorkers: Worker[] | null,
  providers: Provider[] = [],
) => {
  const projection: RunProjection | null =
    projectionWorkers === null
      ? null
      : {
          run: {
            id: RUN_ID,
            projectId: "44444444-4444-4444-8444-444444444444",
            state: "running",
            startedAt: "2026-12-02T18:00:00Z",
            endedAt: null,
            hostSessionId: null,
            resumeCommand: null,
          },
          workers: projectionWorkers,
          transcript,
          interactions: [],
          closedInteractions: {},
          snapshotCursor: 0,
          lastSeq: 0,
        };
  return renderToStaticMarkup(
    <AppContext
      value={appContextStub({
        state: {
          ...initialAppState,
          activeRunId: RUN_ID,
          activeRun: projection,
        },
        providers: { providers, etag: "" },
      })}
    >
      <ViewerPanel />
    </AppContext>,
  );
};

describe("ViewerPanel", () => {
  it("renders the worker tree with the orchestrator selected", () => {
    const html = renderPanel(workers);
    expect(html).toContain('role="tree"');
    expect(html.match(/role="treeitem"/g)).toHaveLength(3);
    expect(html.match(/aria-selected="true"/g)).toHaveLength(1);
    expect(html).toMatch(/aria-level="1"[^>]*aria-selected="true"/);
    expect(html).toMatch(/aria-level="3"/);
    expect(html.match(/aria-expanded="true"/g)).toHaveLength(2);
    expect(html.match(/tabindex="0"/g)).toHaveLength(2);
    expect(html).toContain("Exploración");
    expect(html).toContain("example · model-1 · high");
    expect(html).toContain("Fallido");
    expect(html).toContain("3 min 05 s");
    expect(html).toContain("Hola <strong>raíz</strong>");
    expect(html).not.toContain("Reviso");
    expect(html).not.toMatch(INPUT_CONTROLS);
  });

  it("marks each worker with the color of its known provider", () => {
    const example: Provider = {
      id: "example",
      name: "Example",
      color: "#336699",
      icon: "",
      enabled: true,
      verification: "verificado",
      canEnable: true,
      disabledReason: null,
      quotas: [],
    };
    expect(
      renderPanel(workers, [example]).match(/data-testid="provider-marker"/g),
    ).toHaveLength(3);
    expect(renderPanel(workers)).not.toContain("provider-marker");
  });

  it("shows empty states", () => {
    expect(renderPanel(null)).toContain(
      "Abre una ejecución para ver a sus trabajadores.",
    );
    expect(renderPanel([])).toContain(
      "Aún no hay trabajadores en esta ejecución.",
    );
  });
});

describe("WorkerView", () => {
  const html = renderToStaticMarkup(
    <WorkerView worker={explorer} transcript={transcript} now={0} />,
  );

  it("renders the worker facts and its read-only transcript", () => {
    expect(html).toContain('role="log"');
    expect(html).toContain("Transcripción: Exploración");
    expect(html).toContain("Calidad demostrada");
    expect(html).toContain("src/example.rs");
    expect(html).toContain("Informe <strong>final</strong>");
    expect(html).toContain("Reviso <em>datos</em>");
    expect(html).toContain('aria-busy="true"');
    expect(html).toContain("escribiendo…");
    expect(html).not.toContain("Hola");
  });

  it("folds tool calls with a summarized input and shows errors", () => {
    expect(html).toContain("<details");
    expect(html).toContain("&lt;b&gt;ls&lt;/b&gt;&quot;}…");
    expect(html).toContain("segunda línea");
    expect(html).toContain("permiso denegado");
    expect(html).toContain(" · Error");
    expect(html).toContain("Fin del trabajo");
    expect(html).toContain("código 1");
    expect(html).toContain("Sin acceso");
  });

  it("offers no input controls for the worker", () => {
    expect(html).not.toMatch(INPUT_CONTROLS);
  });
});
