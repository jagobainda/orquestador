import { describe, expect, it } from "vitest";

import type { Project } from "../../api/types";
import { pendingLabel, withRecent } from "./projects";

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
    expect(pendingLabel(1)).toBe("1 solicitud pendiente");
    expect(pendingLabel(3)).toBe("3 solicitudes pendientes");
  });
});
