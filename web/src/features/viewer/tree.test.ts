import { describe, expect, it } from "vitest";

import type { Event, Worker } from "../../api/types";
import type { RunProjection } from "../../app/runState";
import { finishedConsoles, isShown, runTree, type RunTreeNode } from "./tree";

const worker = (
  id: string,
  parentId: string | null,
  startedAt: string | null,
): Worker => ({
  id,
  parentId,
  phase: null,
  role: "implementation",
  provider: "example",
  model: null,
  effort: null,
  selectionReason: null,
  state: "running",
  startedAt,
  durationMs: null,
  exitCode: null,
  assignedFiles: [],
  report: null,
});

const consoleCall = (agentId: string, callId: string): Event => ({
  id: `${agentId}-${callId}`,
  runId: "r",
  agentId,
  parentAgentId: null,
  role: null,
  provider: "claude",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider",
  kind: "tool_use",
  content: {
    callId,
    name: "Bash",
    inputSummary: "",
    console: { command: "ls", description: null, background: false },
  },
});

const consoleResult = (agentId: string, callId: string): Event => ({
  ...consoleCall(agentId, callId),
  id: `result-${agentId}-${callId}`,
  timestamp: "2026-12-02T18:00:03Z",
  kind: "tool_result",
  content: { callId, output: "", isError: false },
});

const projection = (workers: Worker[], transcript: Event[]): RunProjection => ({
  run: {
    id: "r",
    projectId: "p",
    state: "running",
    startedAt: "2026-12-02T18:00:00Z",
    endedAt: null,
    hostSessionId: null,
    resumeCommand: null,
  },
  workers,
  transcript,
  interactions: [],
  closedInteractions: {},
  snapshotCursor: 0,
  lastSeq: 0,
});

const shape = (node: RunTreeNode): unknown =>
  node.children.length === 0
    ? `${node.kind}:${node.id}`
    : [`${node.kind}:${node.id}`, node.children.map(shape)];

describe("runTree", () => {
  it("puts consoles before subagents, sorts siblings by start and adopts orphans", () => {
    const tree = runTree(
      projection(
        [
          worker("root", null, "2026-12-02T18:00:00Z"),
          worker("launch:late", "root", "2026-12-02T18:05:00Z"),
          worker("task:unstarted", "root", null),
          worker("task:early", "root", "2026-12-02T18:01:00Z"),
          worker("task:child", "task:early", "2026-12-02T18:02:00Z"),
          worker("launch:orphan", "launch:missing", null),
        ],
        [consoleCall("root", "c1"), consoleCall("task:early", "c2")],
      ),
    );
    expect(tree.worker?.id).toBe("root");
    expect(shape(tree)).toEqual([
      "root:root",
      [
        "console:root c1",
        ["agent:task:early", ["console:task:early c2", "agent:task:child"]],
        "agent:launch:late",
        "agent:task:unstarted",
        "agent:launch:orphan",
      ],
    ]);
  });

  it("marks open consoles of finished agents as unknown", () => {
    const tree = runTree(
      projection(
        [
          worker("root", null, "2026-12-02T18:00:00Z"),
          {
            ...worker("task:done", "root", "2026-12-02T18:01:00Z"),
            state: "completed",
          },
        ],
        [consoleCall("root", "c1"), consoleCall("task:done", "c2")],
      ),
    );
    const states = (node: RunTreeNode): unknown[] =>
      node.kind === "console"
        ? [[node.id, node.console.state]]
        : node.children.flatMap(states);
    expect(states(tree)).toEqual([
      ["root c1", "running"],
      ["task:done c2", "unknown"],
    ]);
  });

  it("keeps the orchestrator root before its worker exists", () => {
    const tree = runTree(projection([], []));
    expect(tree).toMatchObject({ kind: "root", id: "root", worker: null });
    expect(tree.children).toEqual([]);
  });

  it("hides finished consoles unless their own card shows completed ones", () => {
    const tree = runTree(
      projection(
        [
          worker("root", null, "2026-12-02T18:00:00Z"),
          worker("task:a", "root", "2026-12-02T18:01:00Z"),
        ],
        [
          consoleCall("root", "c1"),
          consoleCall("root", "c2"),
          consoleResult("root", "c2"),
          consoleCall("task:a", "c3"),
          consoleResult("task:a", "c3"),
        ],
      ),
    );
    const [running, done, agent] = tree.children;
    const [finished] = agent.children;
    expect(finishedConsoles(tree)).toBe(1);
    expect(finishedConsoles(agent)).toBe(1);
    expect(isShown(running, new Set())).toBe(true);
    expect(isShown(agent, new Set())).toBe(true);
    expect(isShown(done, new Set())).toBe(false);
    expect(isShown(finished, new Set())).toBe(false);
    expect(isShown(done, new Set(["root"]))).toBe(true);
    expect(isShown(finished, new Set(["root"]))).toBe(false);
    expect(isShown(finished, new Set(["task:a"]))).toBe(true);
  });
});
