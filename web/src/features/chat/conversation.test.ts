import { describe, expect, it } from "vitest";

import type { Event, Permission, Question } from "../../api/types";
import {
  acceptsInput,
  interactionCards,
  orchestratorMessages,
  rememberInteractions,
} from "./conversation";

const envelope = (id: string, agentId: string) => ({
  id,
  runId: "11111111-1111-4111-8111-111111111111",
  agentId,
  parentAgentId: agentId === "root" ? null : "root",
  role: null,
  provider: "example",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider" as const,
});

const message = (id: string, agentId = "root"): Event => ({
  ...envelope(id, agentId),
  kind: "message",
  content: { speaker: "assistant", text: id, provisional: false },
});

const toolUse = (id: string): Event => ({
  ...envelope(id, "root"),
  kind: "tool_use",
  content: { callId: id, name: "Read", inputSummary: "README.md" },
});

const permission = (id: string): Permission => ({
  kind: "permission",
  id,
  sourceAgentId: null,
  createdAt: "2026-12-02T18:00:00Z",
  tool: "Bash",
  inputSummary: "ls",
  rememberRules: [],
});

const question = (id: string): Question => ({
  kind: "question",
  id,
  sourceAgentId: null,
  createdAt: "2026-12-02T18:00:00Z",
  questions: [],
});

describe("orchestratorMessages", () => {
  it("keeps only root messages in transcript order", () => {
    const transcript = [
      message("m1"),
      toolUse("t1"),
      message("w1", "task:a"),
      message("m2"),
    ];
    expect(orchestratorMessages(transcript).map((event) => event.id)).toEqual([
      "m1",
      "m2",
    ]);
  });
});

describe("acceptsInput", () => {
  it("blocks input while a live run is paused or stopping", () => {
    expect(acceptsInput("idle")).toBe(true);
    expect(acceptsInput("awaiting_input")).toBe(true);
    expect(acceptsInput("paused")).toBe(false);
    expect(acceptsInput("stopping")).toBe(false);
    expect(acceptsInput("completed")).toBe(false);
  });
});

describe("rememberInteractions", () => {
  it("appends new full interactions and skips references", () => {
    const first = permission("a");
    const seen = rememberInteractions(
      [],
      [first, { id: "b", kind: "question" }],
    );
    expect(seen).toEqual([first]);
    const next = rememberInteractions(seen, [question("b"), first]);
    expect(next.map((interaction) => interaction.id)).toEqual(["a", "b"]);
  });

  it("returns the same array when nothing is new", () => {
    const seen = [permission("a")];
    expect(rememberInteractions(seen, [permission("a")])).toBe(seen);
    expect(rememberInteractions(seen, [])).toBe(seen);
  });
});

describe("interactionCards", () => {
  const seen = [
    permission("open"),
    question("mine"),
    permission("gone"),
    question("late"),
  ];

  it("shows the exact closing outcome of each closed card", () => {
    const cards = interactionCards(
      seen,
      { mine: "answered", gone: "withdrawn", late: "expired" },
      new Set(),
    );
    expect(cards.map((card) => card.status)).toEqual([
      "open",
      "answered",
      "withdrawn",
      "expired",
    ]);
  });

  it("marks a card answered locally until its closing frame arrives", () => {
    expect(
      interactionCards(seen, {}, new Set(["open"])).map((card) => card.status),
    ).toEqual(["answered", "open", "open", "open"]);
  });
});
