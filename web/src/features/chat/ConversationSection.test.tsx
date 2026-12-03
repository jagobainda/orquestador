import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { Question, RunState } from "../../api/types";
import { AppContext } from "../../app/AppContext";
import { appContextStub } from "../../app/appContextStub";
import type { RunEntry } from "../../app/runState";
import { withProjects } from "./ConversationSection";
import { RunView } from "./RunView";
import { StartPanel, type ModelChoice } from "./StartPanel";

const PROJECT_ID = "44444444-4444-4444-8444-444444444444";

const models: ModelChoice = {
  list: {
    models: [
      { id: "claude-opus-5-5", name: "Claude Opus 5.5" },
      { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5" },
    ],
    defaultModel: "claude-opus-5-5",
  },
  error: null,
};

const question: Question = {
  kind: "question",
  id: "22222222-2222-4222-8222-222222222222",
  sourceAgentId: null,
  createdAt: "2026-12-02T18:00:00Z",
  questions: [
    {
      id: "q1",
      title: "Color",
      prompt: "¿Qué color?",
      multiSelect: false,
      allowFreeText: false,
      options: [{ id: "o1", label: "Azul", description: "Frío" }],
    },
  ],
};

const withContext = (children: ReactNode) =>
  renderToStaticMarkup(
    <AppContext value={appContextStub()}>{children}</AppContext>,
  );

const start = (projectId: string | null, choice: ModelChoice) =>
  withContext(
    <StartPanel
      projectId={projectId}
      models={choice}
      reloadModels={() => {}}
    />,
  );

const entry = (state: RunState, pending: boolean): RunEntry => ({
  runId: "11111111-1111-4111-8111-111111111111",
  connection: "open",
  projection: {
    run: {
      id: "11111111-1111-4111-8111-111111111111",
      projectId: PROJECT_ID,
      state,
      startedAt: "2026-12-02T18:00:00Z",
      endedAt: null,
      hostSessionId: null,
      resumeCommand: null,
    },
    workers: [],
    transcript: [],
    interactions: pending ? [question] : [],
    closedInteractions: {},
    snapshotCursor: 0,
    lastSeq: 0,
  },
});

const runView = (value: RunEntry) =>
  withContext(<RunView entry={value} visible onNew={() => undefined} />);

describe("StartPanel", () => {
  it("shows only the orchestrator card with prompt, model and start", () => {
    const html = start(PROJECT_ID, models);
    expect(html).toContain(">/orquestador</h2>");
    expect(html).toMatch(/<textarea[^>]*aria-label="Prompt del orquestador"/);
    expect(html).toMatch(/<select[^>]*aria-label="Modelo del orquestador"/);
    expect(html).toContain(
      '<option value="claude-opus-5-5" selected="">Claude Opus 5.5</option>',
    );
    expect(html).toContain("Claude Sonnet 5.5");
    expect(html).toMatch(
      /<button type="submit"[^>]*disabled="">Iniciar orquestador/,
    );
    expect(html).not.toContain("<label");
    expect(html).not.toContain("Nueva ejecución");
    expect(html).not.toContain("Subagentes");
  });

  it("explains why the orchestrator cannot start", () => {
    expect(start(null, models)).toContain(
      "Elige un proyecto en la barra lateral.",
    );
    expect(
      start(PROJECT_ID, {
        list: { models: [], defaultModel: null },
        error: null,
      }),
    ).toContain("No hay modelos de Claude habilitados.");
    expect(start(PROJECT_ID, { list: null, error: "Sin conexión." })).toContain(
      "Sin conexión.",
    );
  });
});

describe("RunView", () => {
  it("shows the tree, the orchestrator button with pending requests and the dialog", () => {
    const html = runView(entry("awaiting_input", true));
    expect(html).toContain('aria-label="Árbol de subagentes"');
    expect(html).toMatch(
      /<button type="button"[^>]*>Orquestador <span[^>]*>1 pendiente<\/span><\/button>/,
    );
    expect(html).toMatch(
      /<dialog[^>]*aria-labelledby="([^"]+)".*id="\1"[^>]*>Conversación del orquestador/s,
    );
    expect(html).toContain("Cerrar");
    expect(html).toContain("Detener orquestador");
    expect(html).toContain("¿Qué color?");
    expect(html).toContain("Mensaje para el orquestador");
    expect(html).not.toContain("Nueva ejecución");
  });

  it("offers a new run once the run has ended", () => {
    const html = runView(entry("completed", false));
    expect(html).toContain("Nueva ejecución");
    expect(html).not.toContain("pendiente");
    expect(html).not.toContain("Detener orquestador");
  });

  it("waits for the run to load", () => {
    expect(
      runView({ runId: "r", connection: "connecting", projection: null }),
    ).toContain("Cargando ejecución…");
  });
});

describe("withProjects", () => {
  it("keeps mounted projects and appends new ones once", () => {
    const mounted = ["a"];
    expect(withProjects(mounted, [null, "a"])).toBe(mounted);
    expect(withProjects(mounted, ["b", "a", "b"])).toEqual(["a", "b"]);
  });
});
