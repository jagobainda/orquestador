import { describe, expect, it } from "vitest";

import type { Project, Run } from "../../api/types";
import type { RunEntry } from "../../app/runState";
import {
  livePending,
  pendingLabel,
  RUN_STATE_LABELS,
  withRecent,
} from "./projects";

const project = (id: string): Project => ({
  id,
  path: `C:\\${id}`,
  lastOpenedAt: "2026-12-02T18:00:00Z",
});

describe("withRecent", () => {
  it("moves the opened project first without duplicates", () => {
    const projects = [project("a"), project("b"), project("c")];
    expect(withRecent(projects, project("b")).map(({ id }) => id)).toEqual([
      "b",
      "a",
      "c",
    ]);
    expect(withRecent(projects, project("d")).map(({ id }) => id)).toEqual([
      "d",
      "a",
      "b",
      "c",
    ]);
  });
});

describe("pendingLabel", () => {
  it("uses singular and plural forms", () => {
    expect(pendingLabel(1)).toBe("1 pendiente");
    expect(pendingLabel(3)).toBe("3 pendientes");
  });
});

describe("livePending", () => {
  const entry = (state: Run["state"], pending: number): RunEntry => ({
    runId: "r",
    connection: "open",
    projection: {
      run: {
        id: "r",
        projectId: "p",
        state,
        startedAt: "2026-12-02T18:00:00Z",
        endedAt: null,
        hostSessionId: null,
        resumeCommand: null,
      },
      workers: [],
      transcript: [],
      interactions: Array.from({ length: pending }, (_, index) => ({
        id: `i-${index}`,
        kind: "question" as const,
      })),
      closedInteractions: {},
      snapshotCursor: 0,
      lastSeq: 0,
    },
  });

  it("counts pending requests only for live runs", () => {
    expect(livePending(entry("awaiting_input", 2))).toBe(2);
    expect(livePending(entry("running", 0))).toBe(0);
    expect(livePending(entry("paused", 0))).toBe(0);
    expect(livePending(entry("completed", 0))).toBeNull();
    expect(
      livePending({ runId: "r", connection: "connecting", projection: null }),
    ).toBeNull();
    expect(livePending(undefined)).toBeNull();
  });
});

it("labels paused runs in Spanish", () => {
  expect(RUN_STATE_LABELS.paused).toBe("En pausa");
});
