import { describe, expect, it } from "vitest";

import type {
  Event,
  Frame,
  Permission,
  Project,
  Run,
  RunSnapshot,
  Worker,
} from "../api/types";
import {
  appReducer,
  applyFrames,
  initialAppState,
  isRunLive,
  projectRun,
  unresolvedInteractionIds,
  visibleRun,
  workerTree,
  type AppState,
} from "./runState";

const RUN_ID = "11111111-1111-4111-8111-111111111111";
const PROJECT: Project = {
  id: "44444444-4444-4444-8444-444444444444",
  path: "C:\\proyecto",
  lastOpenedAt: "2026-12-02T18:00:00Z",
};

const run = (state: Run["state"] = "running"): Run => ({
  id: RUN_ID,
  projectId: PROJECT.id,
  state,
  startedAt: "2026-12-02T18:00:00Z",
  endedAt: null,
  hostSessionId: null,
  resumeCommand: null,
});

const worker = (
  id: string,
  parentId: string | null,
  state: Worker["state"] = "running",
): Worker => ({
  id,
  parentId,
  phase: null,
  role: parentId === null ? "orchestrator" : "implementation",
  provider: "example",
  model: null,
  effort: null,
  selectionReason: null,
  state,
  startedAt: null,
  durationMs: null,
  exitCode: null,
  assignedFiles: [],
  report: null,
});

const message = (id: string, text: string, provisional = false): Event => ({
  id,
  runId: RUN_ID,
  agentId: "root",
  parentAgentId: null,
  role: "orchestrator",
  provider: "claude",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider",
  kind: "message",
  content: { speaker: "assistant", text, provisional },
});

const permission = (id: string): Permission => ({
  kind: "permission",
  id,
  sourceAgentId: null,
  createdAt: "2026-12-02T18:00:00Z",
  tool: "Bash",
  inputSummary: "npm test",
  rememberRules: [{ toolName: "Bash", ruleContent: "npm test" }],
});

const snapshot = (overrides: Partial<RunSnapshot> = {}): RunSnapshot => ({
  run: run(),
  workers: [worker("root", null)],
  interactions: [],
  cursor: 0,
  ...overrides,
});

const transcript = (seq: number, event: Event): Frame => ({
  seq,
  type: "transcript.upserted",
  data: event,
});
const upserted = (seq: number, data: Worker): Frame => ({
  seq,
  type: "worker.upserted",
  data,
});

describe("projectRun", () => {
  it("hydrates the transcript and keeps the snapshot authoritative up to its cursor", () => {
    const projection = projectRun(
      snapshot({
        cursor: 3,
        workers: [worker("root", null, "completed")],
        interactions: [permission("p-2")],
        run: run("awaiting_input"),
      }),
      [
        transcript(1, message("m-1", "Hola")),
        upserted(2, worker("root", null, "running")),
        { seq: 3, type: "interaction.opened", data: permission("p-1") },
        transcript(4, message("m-2", "Sigo")),
        { seq: 5, type: "run.updated", data: run("running") },
      ],
    );
    expect(projection.transcript.map((event) => event.id)).toEqual([
      "m-1",
      "m-2",
    ]);
    expect(projection.workers[0].state).toBe("completed");
    expect(projection.interactions.map((item) => item.id)).toEqual(["p-2"]);
    expect(projection.run.state).toBe("running");
    expect(projection.lastSeq).toBe(5);
  });
});

describe("applyFrames", () => {
  const base = projectRun(snapshot(), []);

  it("applies frames in sequence order and ignores duplicates", () => {
    const next = applyFrames(base, [
      transcript(1, message("m-1", "uno")),
      transcript(1, message("m-1", "duplicado")),
      transcript(2, message("m-2", "dos")),
    ]);
    const again = applyFrames(next, [transcript(2, message("m-3", "tarde"))]);
    expect(again.transcript.map((event) => event.content)).toMatchObject([
      { text: "uno" },
      { text: "dos" },
    ]);
    expect(again.lastSeq).toBe(2);
  });

  it("does not apply frames after a gap", () => {
    const next = applyFrames(base, [
      transcript(1, message("m-1", "uno")),
      transcript(3, message("m-3", "tres")),
      transcript(4, message("m-4", "cuatro")),
    ]);
    expect(next.transcript.map((event) => event.id)).toEqual(["m-1"]);
    expect(next.lastSeq).toBe(1);
    const replayed = applyFrames(next, [
      transcript(2, message("m-2", "dos")),
      transcript(3, message("m-3", "tres")),
    ]);
    expect(replayed.transcript.map((event) => event.id)).toEqual([
      "m-1",
      "m-2",
      "m-3",
    ]);
  });

  it("replaces a provisional message in place", () => {
    const next = applyFrames(base, [
      transcript(1, message("m-1", "Bor", true)),
      transcript(2, message("m-2", "otro")),
      transcript(3, message("m-1", "Borrador final")),
    ]);
    expect(next.transcript.map((event) => event.content)).toMatchObject([
      { text: "Borrador final", provisional: false },
      { text: "otro" },
    ]);
  });

  it("does not mutate the previous projection", () => {
    const next = applyFrames(base, [
      transcript(1, message("m-1", "uno")),
      upserted(2, worker("task:a", "root")),
    ]);
    expect(base.transcript).toEqual([]);
    expect(base.workers).toHaveLength(1);
    expect(next.workers).toHaveLength(2);
  });

  it("updates the run", () => {
    const next = applyFrames(base, [
      { seq: 1, type: "run.updated", data: run("completed") },
    ]);
    expect(next.run.state).toBe("completed");
    expect(isRunLive(next.run.state)).toBe(false);
    expect(isRunLive("stopping")).toBe(true);
  });

  it("keeps a paused run live and continues applying frames after pause", () => {
    const paused = applyFrames(base, [
      { seq: 1, type: "interaction.opened", data: permission("p-1") },
      { seq: 2, type: "run.updated", data: run("paused") },
      {
        seq: 3,
        type: "interaction.closed",
        data: { id: "p-1", outcome: "withdrawn" },
      },
    ]);
    expect(paused.run.state).toBe("paused");
    expect(isRunLive(paused.run.state)).toBe(true);
    expect(paused.interactions).toEqual([]);
    expect(paused.closedInteractions).toEqual({ "p-1": "withdrawn" });

    const resumed = applyFrames(paused, [
      { seq: 4, type: "run.updated", data: run("running") },
    ]);
    expect(resumed.run.state).toBe("running");
    expect(resumed.lastSeq).toBe(4);
  });

  it("opens and closes interactions, resolving references later", () => {
    const next = applyFrames(base, [
      { seq: 1, type: "interaction.opened", data: permission("p-1") },
      {
        seq: 2,
        type: "interaction.opened",
        data: { id: "p-2", kind: "permission" },
      },
      {
        seq: 3,
        type: "interaction.opened",
        data: { id: "p-1", kind: "permission" },
      },
    ]);
    expect(next.interactions[0]).toEqual(permission("p-1"));
    expect(unresolvedInteractionIds(next)).toEqual(["p-2"]);
    const closed = applyFrames(next, [
      {
        seq: 4,
        type: "interaction.closed",
        data: { id: "p-1", outcome: "answered" },
      },
    ]);
    expect(closed.interactions.map((item) => item.id)).toEqual(["p-2"]);
    expect(closed.closedInteractions).toEqual({ "p-1": "answered" });
    expect(next.closedInteractions).toEqual({});
  });

  it("keeps the outcome of interactions closed before the snapshot cursor", () => {
    const projection = projectRun(snapshot({ cursor: 2 }), [
      { seq: 1, type: "interaction.opened", data: permission("p-1") },
      {
        seq: 2,
        type: "interaction.closed",
        data: { id: "p-1", outcome: "withdrawn" },
      },
    ]);
    expect(projection.interactions).toEqual([]);
    expect(projection.closedInteractions).toEqual({ "p-1": "withdrawn" });
  });
});

describe("workerTree", () => {
  it("rebuilds the tree from upserted workers", () => {
    const projection = applyFrames(projectRun(snapshot(), []), [
      upserted(1, worker("launch:a", "root")),
      upserted(2, worker("task:b", "launch:a")),
      upserted(3, worker("launch:c", "root")),
      upserted(4, worker("task:b", "launch:c", "completed")),
      upserted(5, worker("launch:orphan", "launch:missing")),
    ]);
    const shape = (nodes: ReturnType<typeof workerTree>): unknown =>
      nodes.map((node) => [node.worker.id, shape(node.children)]);
    expect(shape(workerTree(projection.workers))).toEqual([
      [
        "root",
        [
          ["launch:a", []],
          ["launch:c", [["task:b", []]]],
        ],
      ],
      ["launch:orphan", []],
    ]);
    expect(projection.workers.find((item) => item.id === "task:b")?.state).toBe(
      "completed",
    );
  });
});

describe("appReducer", () => {
  const OTHER_PROJECT = "55555555-5555-4555-8555-555555555555";
  const OTHER_RUN = "66666666-6666-4666-8666-666666666666";
  const opened: AppState = appReducer(
    appReducer(initialAppState, { type: "project.selected", project: PROJECT }),
    { type: "run.opened", projectId: PROJECT.id, runId: RUN_ID },
  );
  const loaded = appReducer(opened, {
    type: "run.loaded",
    projection: projectRun(snapshot(), []),
  });
  const both = appReducer(
    appReducer(loaded, {
      type: "run.opened",
      projectId: OTHER_PROJECT,
      runId: OTHER_RUN,
    }),
    {
      type: "run.loaded",
      projection: projectRun(
        snapshot({ run: { ...run(), id: OTHER_RUN } }),
        [],
      ),
    },
  );

  it("loads only runs that are open", () => {
    expect(visibleRun(loaded)?.projection?.run.id).toBe(RUN_ID);
    const other = appReducer(opened, {
      type: "run.loaded",
      projection: projectRun(snapshot({ run: { ...run(), id: "otra" } }), []),
    });
    expect(other).toBe(opened);
  });

  it("keeps one run per project and applies frames by run", () => {
    const frame = transcript(1, message("m-1", "uno"));
    const next = appReducer(both, {
      type: "run.frames",
      runId: OTHER_RUN,
      frames: [frame],
    });
    expect(next.runs[OTHER_PROJECT]?.projection?.transcript).toHaveLength(1);
    expect(next.runs[PROJECT.id]).toBe(both.runs[PROJECT.id]);
    expect(
      appReducer(both, { type: "run.frames", runId: "otra", frames: [frame] }),
    ).toBe(both);
  });

  it("fills interaction references from a later snapshot", () => {
    const withRef = appReducer(loaded, {
      type: "run.frames",
      runId: RUN_ID,
      frames: [
        {
          seq: 1,
          type: "interaction.opened",
          data: { id: "p-1", kind: "permission" },
        },
      ],
    });
    const resolved = appReducer(withRef, {
      type: "interactions.resolved",
      runId: RUN_ID,
      interactions: [permission("p-1")],
    });
    const projection = visibleRun(resolved)?.projection ?? null;
    expect(projection?.interactions).toEqual([permission("p-1")]);
    expect(unresolvedInteractionIds(projection)).toEqual([]);
  });

  it("keeps every run when another project is selected", () => {
    const switched = appReducer(both, {
      type: "project.selected",
      project: { ...PROJECT, id: OTHER_PROJECT },
    });
    expect(visibleRun(switched)?.runId).toBe(OTHER_RUN);
    expect(switched.runs).toBe(both.runs);
    expect(
      visibleRun(
        appReducer(switched, { type: "project.selected", project: null }),
      ),
    ).toBeNull();
  });

  it("keeps the loaded run when it is reopened and resets it for another run", () => {
    expect(
      appReducer(loaded, {
        type: "run.opened",
        projectId: PROJECT.id,
        runId: RUN_ID,
      }),
    ).toBe(loaded);
    expect(
      visibleRun(
        appReducer(loaded, {
          type: "run.opened",
          projectId: PROJECT.id,
          runId: "otra",
        }),
      ),
    ).toEqual({ runId: "otra", projection: null, connection: "connecting" });
  });

  it("restores active runs without touching runs already open", () => {
    const restored = appReducer(loaded, {
      type: "runs.restored",
      activeRuns: [
        {
          runId: RUN_ID,
          projectId: PROJECT.id,
          state: "running",
          pendingInteractions: 0,
        },
        {
          runId: OTHER_RUN,
          projectId: OTHER_PROJECT,
          state: "paused",
          pendingInteractions: 0,
        },
      ],
    });
    expect(restored.runs[PROJECT.id]).toBe(loaded.runs[PROJECT.id]);
    expect(restored.runs[OTHER_PROJECT]?.runId).toBe(OTHER_RUN);
    expect(appReducer(loaded, { type: "runs.restored", activeRuns: [] })).toBe(
      loaded,
    );
  });

  it("closes the run of one project only", () => {
    const closed = appReducer(both, {
      type: "run.closed",
      projectId: PROJECT.id,
    });
    expect(closed.runs[PROJECT.id]).toBeUndefined();
    expect(closed.runs[OTHER_PROJECT]).toBe(both.runs[OTHER_PROJECT]);
  });

  it("tracks connection status by run and authentication loss", () => {
    const state = appReducer(
      appReducer(both, {
        type: "connection.changed",
        runId: OTHER_RUN,
        status: "open",
      }),
      { type: "auth.lost" },
    );
    expect(state.runs[OTHER_PROJECT]?.connection).toBe("open");
    expect(state.runs[PROJECT.id]?.connection).toBe("connecting");
    expect(state.authLost).toBe(true);
  });
});
