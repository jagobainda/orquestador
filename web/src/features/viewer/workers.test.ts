import { describe, expect, it } from "vitest";

import type { Worker } from "../../api/types";
import { workerTree } from "../../app/runState";
import {
  formatDuration,
  modelLine,
  outcomeLabel,
  roleLabel,
  treeKeyAction,
  visibleRows,
  workerDuration,
} from "./workers";

const worker = (
  id: string,
  parentId: string | null,
  startedAt: string | null,
  overrides: Partial<Worker> = {},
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
  ...overrides,
});

const workers = [
  worker("root", null, "2026-12-02T18:00:00Z", { role: "orchestrator" }),
  worker("launch:late", "root", "2026-12-02T18:05:00Z"),
  worker("task:unstarted", "root", null),
  worker("task:early", "root", "2026-12-02T18:01:00Z"),
  worker("task:grandchild", "task:early", "2026-12-02T18:02:00Z"),
];

const ids = (rows: ReturnType<typeof visibleRows>) =>
  rows.map((row) => row.worker.id);

describe("visibleRows", () => {
  it("flattens depth first with children ordered by start time", () => {
    const rows = visibleRows(workerTree(workers), new Set());
    expect(ids(rows)).toEqual([
      "root",
      "task:early",
      "task:grandchild",
      "launch:late",
      "task:unstarted",
    ]);
    expect(rows.map((row) => row.level)).toEqual([1, 2, 3, 2, 2]);
    expect(rows.map((row) => [row.posInSet, row.setSize])).toEqual([
      [1, 1],
      [1, 3],
      [1, 1],
      [2, 3],
      [3, 3],
    ]);
    expect(rows.map((row) => row.expanded)).toEqual([
      true,
      true,
      null,
      null,
      null,
    ]);
    expect(rows[2].parentId).toBe("task:early");
  });

  it("hides the descendants of collapsed workers", () => {
    const rows = visibleRows(workerTree(workers), new Set(["task:early"]));
    expect(ids(rows)).toEqual([
      "root",
      "task:early",
      "launch:late",
      "task:unstarted",
    ]);
    expect(rows[1].expanded).toBe(false);
  });

  it("keeps orphans as top-level rows", () => {
    const rows = visibleRows(
      workerTree([...workers, worker("launch:orphan", "missing", null)]),
      new Set(),
    );
    expect(rows.at(-1)).toMatchObject({
      level: 1,
      parentId: null,
      posInSet: 2,
      setSize: 2,
    });
  });
});

describe("treeKeyAction", () => {
  const rows = visibleRows(workerTree(workers), new Set());
  const collapsedRows = visibleRows(
    workerTree(workers),
    new Set(["task:early"]),
  );

  it("moves through visible rows", () => {
    expect(treeKeyAction(rows, "task:early", "ArrowDown")).toEqual({
      type: "select",
      id: "task:grandchild",
    });
    expect(treeKeyAction(rows, "task:early", "ArrowUp")).toEqual({
      type: "select",
      id: "root",
    });
    expect(treeKeyAction(rows, "root", "ArrowUp")).toBeNull();
    expect(treeKeyAction(rows, "task:unstarted", "ArrowDown")).toBeNull();
    expect(treeKeyAction(rows, "launch:late", "Home")?.id).toBe("root");
    expect(treeKeyAction(rows, "root", "End")?.id).toBe("task:unstarted");
  });

  it("expands, enters, collapses and climbs the tree", () => {
    expect(treeKeyAction(collapsedRows, "task:early", "ArrowRight")).toEqual({
      type: "toggle",
      id: "task:early",
    });
    expect(treeKeyAction(rows, "task:early", "ArrowRight")).toEqual({
      type: "select",
      id: "task:grandchild",
    });
    expect(treeKeyAction(rows, "task:grandchild", "ArrowRight")).toBeNull();
    expect(treeKeyAction(rows, "task:early", "ArrowLeft")).toEqual({
      type: "toggle",
      id: "task:early",
    });
    expect(treeKeyAction(rows, "task:grandchild", "ArrowLeft")).toEqual({
      type: "select",
      id: "task:early",
    });
    expect(treeKeyAction(collapsedRows, "root", "ArrowLeft")).toEqual({
      type: "toggle",
      id: "root",
    });
    expect(treeKeyAction(rows, "root", "Enter")).toBeNull();
  });
});

describe("formatDuration", () => {
  it("formats seconds, minutes and hours", () => {
    expect(formatDuration(850)).toBe("0 s");
    expect(formatDuration(45_900)).toBe("45 s");
    expect(formatDuration(185_000)).toBe("3 min 05 s");
    expect(formatDuration(3_720_000)).toBe("1 h 02 min");
  });
});

describe("workerDuration", () => {
  const now = Date.parse("2026-12-02T18:01:30Z");

  it("prefers the recorded duration", () => {
    expect(
      workerDuration(
        worker("a", null, "2026-12-02T18:00:00Z", {
          state: "completed",
          durationMs: 4000,
        }),
        now,
      ),
    ).toBe(4000);
  });

  it("counts elapsed time only for live workers with a start", () => {
    expect(workerDuration(worker("a", null, "2026-12-02T18:00:00Z"), now)).toBe(
      90_000,
    );
    expect(workerDuration(worker("a", null, null), now)).toBeNull();
    expect(
      workerDuration(
        worker("a", null, "2026-12-02T18:00:00Z", { state: "unknown" }),
        now,
      ),
    ).toBeNull();
  });
});

describe("labels", () => {
  it("describes roles, outcomes and models in Spanish", () => {
    expect(roleLabel("orchestrator")).toBe("Orquestador");
    expect(roleLabel(null)).toBe("Sin rol");
    expect(outcomeLabel("succeeded")).toBe("Completado");
    expect(outcomeLabel("timed_out")).toBe("Tiempo agotado");
    expect(
      modelLine(worker("a", null, null, { model: "model-1", effort: "high" })),
    ).toBe("example · model-1 · high");
    expect(modelLine(worker("a", null, null))).toBe("example");
  });
});
