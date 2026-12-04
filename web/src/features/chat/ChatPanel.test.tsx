import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import type { Event, Permission, Question, RunState } from "../../api/types";
import { AppContext } from "../../app/AppContext";
import { appContextStub } from "../../app/appContextStub";
import type { RunProjection } from "../../app/runState";
import { ChatPanel } from "./ChatPanel";

const RUN_ID = "11111111-1111-4111-8111-111111111111";

const message = (
  id: string,
  speaker: "user" | "assistant",
  text: string,
): Event => ({
  id,
  runId: RUN_ID,
  agentId: "root",
  parentAgentId: null,
  role: "orchestrator",
  provider: "example",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider",
  kind: "message",
  content: { speaker, text, provisional: false },
});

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
      allowFreeText: true,
      options: [
        { id: "o1", label: "Azul", description: "Frío" },
        { id: "o2", label: "Rojo", description: "Cálido" },
      ],
    },
  ],
};

const permission: Permission = {
  kind: "permission",
  id: "33333333-3333-4333-8333-333333333333",
  sourceAgentId: "task:a",
  createdAt: "2026-12-02T18:00:00Z",
  tool: "Bash",
  inputSummary: '{"command":"<b>ls</b>"}',
  rememberRules: [
    { toolName: "Bash", ruleContent: "<b>ls</b> *" },
    { toolName: "Read", ruleContent: null },
  ],
};

const render = (state: RunState) => {
  const projection: RunProjection = {
    run: {
      id: RUN_ID,
      projectId: "44444444-4444-4444-8444-444444444444",
      state,
      startedAt: "2026-12-02T18:00:00Z",
      endedAt: null,
      hostSessionId: null,
      resumeCommand: null,
    },
    workers: [],
    transcript: [
      message("m1", "user", "Hola"),
      message("m2", "assistant", "**Inicio** el trabajo."),
    ],
    interactions: [question, permission],
    closedInteractions: {},
    snapshotCursor: 0,
    lastSeq: 0,
  };
  return renderToStaticMarkup(
    <AppContext value={appContextStub()}>
      <ChatPanel projection={projection} />
    </AppContext>,
  );
};

describe("ChatPanel", () => {
  it("renders the conversation and open interaction cards", () => {
    const html = render("awaiting_input");
    expect(html).toContain('role="log"');
    expect(html).toContain("<strong>Inicio</strong>");
    expect(html).toContain("Tú");
    expect(html.match(/Pendiente de tu respuesta/g)).toHaveLength(2);
    expect(html.match(/type="radio"/g)).toHaveLength(3);
    expect(html).toContain("Otro");
    expect(html).toContain("&lt;b&gt;ls&lt;/b&gt;");
    expect(html).toContain("Recordar este permiso durante la sesión");
    expect(html).toContain(
      "<li>Bash(&lt;b&gt;ls&lt;/b&gt; *)</li><li>Read</li>",
    );
    expect(html).toContain("Permitir una vez");
    expect(html).toContain("task:a");
    expect(html).not.toContain("<fieldset disabled");
  });

  it("disables the composer when the run no longer accepts input", () => {
    const html = render("stopping");
    expect(html).toContain("La ejecución no admite mensajes ahora.");
    expect(html).toMatch(/<textarea[^>]*disabled/);
  });

  it("disables the composer and both kinds of interaction while paused", () => {
    const html = render("paused");
    expect(html).toMatch(/<textarea[^>]*disabled/);
    expect(html).toMatch(/<button type="submit"[^>]*disabled="">Enviar/);
    expect(html.match(/<fieldset disabled=""/g)).toHaveLength(2);
    expect(html).toContain("Reanuda el orquestador para escribir.");
  });
});
