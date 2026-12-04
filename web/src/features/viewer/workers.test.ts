import { describe, expect, it } from "vitest";

import type { Run, Worker } from "../../api/types";
import {
  focusTarget,
  formatClock,
  formatDuration,
  modelLine,
  outcomeLabel,
  roleLabel,
  runDuration,
  treeKeyAction,
  type TreeNode,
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

const node = (id: string, ...children: TreeNode[]): TreeNode => ({
  id,
  children,
});

const nodes = [
  node(
    "root",
    node("task:early", node("task:grandchild")),
    node("launch:late"),
    node("task:unstarted"),
  ),
];

const ids = (rows: ReturnType<typeof visibleRows>) => rows.map((row) => row.id);

const consoleNode = (id: string): TreeNode => ({
  id,
  kind: "console",
  children: [],
});

const consoleTree: TreeNode[] = [
  {
    ...node(
      "root",
      consoleNode("c1"),
      {
        ...node("task:a", consoleNode("c2"), node("task:child")),
        kind: "agent",
      },
      node("task:b"),
    ),
    kind: "root",
  },
];

describe("visibleRows", () => {
  it("flattens depth first in the given order", () => {
    const rows = visibleRows(nodes, new Set());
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
    expect(rows.map((row) => row.folded)).toEqual([
      false,
      false,
      false,
      false,
      false,
    ]);
    expect(rows[2].parentId).toBe("task:early");
  });

  it("folds only the own consoles of a node and keeps its subagents", () => {
    const rows = visibleRows(consoleTree, new Set(["root", "task:a"]));
    expect(ids(rows)).toEqual(["root", "task:a", "task:child", "task:b"]);
    expect(rows.map((row) => row.folded)).toEqual([true, true, false, false]);
    expect(rows.find((row) => row.id === "task:child")).toMatchObject({
      level: 3,
      parentId: "task:a",
    });
  });

  it("marks consoles as leaves that cannot fold", () => {
    const rows = visibleRows(consoleTree, new Set(["c1"]));
    expect(ids(rows)).toEqual([
      "root",
      "c1",
      "task:a",
      "c2",
      "task:child",
      "task:b",
    ]);
    expect(rows[1].folded).toBeNull();
  });

  it("drops filtered nodes and numbers only the shown siblings", () => {
    const rows = visibleRows(
      consoleTree,
      new Set(),
      (child) => child.id !== "c1" && child.id !== "task:b",
    );
    expect(ids(rows)).toEqual(["root", "task:a", "c2", "task:child"]);
    expect(rows[1]).toMatchObject({ posInSet: 1, setSize: 1 });
  });

  it("numbers each kind of sibling as its own set", () => {
    const rows = visibleRows(
      [
        {
          id: "root",
          kind: "root",
          children: [
            { id: "c1", kind: "console", children: [] },
            { id: "c2", kind: "console", children: [] },
            { id: "task:a", kind: "agent", children: [] },
          ],
        },
      ],
      new Set(),
    );
    expect(rows.map((row) => [row.id, row.posInSet, row.setSize])).toEqual([
      ["root", 1, 1],
      ["c1", 1, 2],
      ["c2", 2, 2],
      ["task:a", 1, 1],
    ]);
  });

  it("keeps orphans as top-level rows", () => {
    const rows = visibleRows([...nodes, node("launch:orphan")], new Set());
    expect(rows.at(-1)).toMatchObject({
      level: 1,
      parentId: null,
      posInSet: 2,
      setSize: 2,
    });
  });
});

describe("focusTarget", () => {
  const allRows = visibleRows(consoleTree, new Set());

  it("keeps a visible node and falls back to its nearest shown ancestor", () => {
    const folded = visibleRows(consoleTree, new Set(["task:a"]));
    expect(focusTarget(folded, allRows, "task:child")).toBe("task:child");
    expect(focusTarget(folded, allRows, "c2")).toBe("task:a");
    const filtered = visibleRows(
      consoleTree,
      new Set(),
      (child) => child.kind !== "console",
    );
    expect(focusTarget(filtered, allRows, "c1")).toBe("root");
    expect(focusTarget(filtered, allRows, "missing")).toBe("root");
  });
});

describe("treeKeyAction", () => {
  const rows = visibleRows(nodes, new Set());
  const foldedRows = visibleRows(nodes, new Set(["task:early"]));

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

  it("unfolds, enters, folds and climbs the tree", () => {
    expect(treeKeyAction(foldedRows, "task:early", "ArrowRight")).toEqual({
      type: "toggle",
      id: "task:early",
    });
    expect(treeKeyAction(rows, "task:early", "ArrowRight")).toEqual({
      type: "select",
      id: "task:grandchild",
    });
    expect(treeKeyAction(rows, "task:grandchild", "ArrowRight")).toBeNull();
    expect(treeKeyAction(rows, "launch:late", "ArrowRight")).toBeNull();
    expect(treeKeyAction(rows, "task:early", "ArrowLeft")).toEqual({
      type: "toggle",
      id: "task:early",
    });
    expect(treeKeyAction(foldedRows, "task:early", "ArrowLeft")).toEqual({
      type: "select",
      id: "root",
    });
    expect(treeKeyAction(rows, "root", "ArrowLeft")).toEqual({
      type: "toggle",
      id: "root",
    });
    expect(treeKeyAction(rows, "root", "Enter")).toBeNull();
  });

  it("enters the subagents of a folded node", () => {
    const folded = visibleRows(consoleTree, new Set(["task:a"]));
    expect(treeKeyAction(folded, "task:a", "ArrowDown")).toEqual({
      type: "select",
      id: "task:child",
    });
    expect(treeKeyAction(folded, "task:child", "ArrowLeft")).toEqual({
      type: "toggle",
      id: "task:child",
    });
    expect(
      treeKeyAction(
        visibleRows(consoleTree, new Set(["task:a", "task:child"])),
        "task:child",
        "ArrowLeft",
      ),
    ).toEqual({ type: "select", id: "task:a" });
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

describe("formatClock", () => {
  it("formats minutes and seconds, adding hours when needed", () => {
    expect(formatClock(850)).toBe("00:00");
    expect(formatClock(185_000)).toBe("03:05");
    expect(formatClock(3_725_000)).toBe("1:02:05");
  });
});

describe("runDuration", () => {
  const now = Date.parse("2026-12-02T18:01:30Z");
  const run = (state: Run["state"], endedAt: string | null): Run => ({
    id: "r",
    projectId: "p",
    state,
    startedAt: "2026-12-02T18:00:00Z",
    endedAt,
    hostSessionId: null,
    resumeCommand: null,
  });

  it("counts until the end or, while live, until now", () => {
    expect(runDuration(run("running", null), now)).toBe(90_000);
    expect(runDuration(run("completed", "2026-12-02T18:00:10Z"), now)).toBe(
      10_000,
    );
    expect(runDuration(run("interrupted", null), now)).toBeNull();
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
