import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { Event, EventBody, Provider, Worker } from "../../api/types";
import { AppContext } from "../../app/AppContext";
import { appContextStub } from "../../app/appContextStub";
import type { RunProjection } from "../../app/runState";
import { RunTree } from "./RunTree";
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

const consoleCall = event("c1", "task:a", {
  kind: "tool_use",
  content: {
    callId: "call_2",
    name: "Bash",
    inputSummary: "npm test",
    console: { command: "npm test", description: "Pruebas", background: false },
  },
});

const renderTree = (
  projectionWorkers: Worker[],
  providers: Provider[] = [],
  extra: Event[] = [],
) => {
  const projection: RunProjection = {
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
    transcript: [...transcript, ...extra],
    interactions: [],
    closedInteractions: {},
    snapshotCursor: 0,
    lastSeq: 0,
  };
  return renderToStaticMarkup(
    <AppContext value={appContextStub({ providers: { providers, etag: "" } })}>
      <RunTree projection={projection} visible />
    </AppContext>,
  );
};

describe("RunTree", () => {
  it("renders the run as a tree with the orchestrator at the top", () => {
    const html = renderTree(workers);
    expect(html).toContain('role="tree" aria-label="Árbol de subagentes"');
    expect(html.match(/role="treeitem"/g)).toHaveLength(3);
    expect(html.match(/role="group"/g)).toHaveLength(2);
    expect(html.match(/aria-selected="true"/g)).toHaveLength(1);
    expect(html).toMatch(
      /data-node-id="root" aria-level="1"[^>]*aria-selected="true"/,
    );
    expect(html).toMatch(/aria-level="3"/);
    expect(html.match(/aria-expanded="true"/g)).toHaveLength(2);
    expect(html).toContain("Orquestador");
    expect(html).toContain("En curso");
    expect(html).toContain("Exploración");
    expect(html).toContain("example · model-1 · high");
    expect(html).toContain("Fallido");
    expect(html).toContain("03:05");
    expect(html).toContain("Transcripción: Exploración");
    expect(html).toContain("Transcripción: Implementación");
    expect(html).toContain("Reviso <em>datos</em>");
    expect(html).not.toContain("raíz");
    expect(html).not.toMatch(INPUT_CONTROLS);
  });

  it("shows console actions as branches of their agent, unknown once it ended", () => {
    const html = renderTree(workers, [], [consoleCall]);
    expect(html.match(/role="treeitem"/g)).toHaveLength(4);
    expect(html).toMatch(
      /data-node-id="task:a call_2" aria-level="3" aria-posinset="1" aria-setsize="1"[^>]*>.*Consola.*Pruebas.*Desconocido/,
    );
    expect(html).toMatch(
      /data-node-id="launch:b" aria-level="3" aria-posinset="1" aria-setsize="1"/,
    );
    expect(html).toContain('title="npm test"');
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
      renderTree(workers, [example]).match(/data-testid="provider-marker"/g),
    ).toHaveLength(3);
    expect(renderTree(workers)).not.toContain("provider-marker");
  });

  it("keeps the orchestrator node and an empty state without subagents", () => {
    const html = renderTree([]);
    expect(html.match(/role="treeitem"/g)).toHaveLength(1);
    expect(html).toContain("Orquestador");
    expect(html).toContain("Aún no hay subagentes en esta ejecución.");
  });
});

describe("WorkerView", () => {
  const html = renderToStaticMarkup(
    <WorkerView worker={explorer} transcript={transcript} />,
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
