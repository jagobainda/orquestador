import { describe, expect, it } from "vitest";

import type { Stat } from "../../api/types";
import {
  filterOptions,
  isUnfiltered,
  STAT_COLUMNS,
  statCells,
  statKey,
  withFilter,
} from "./stats";

const stat = (overrides: Partial<Stat> = {}): Stat => ({
  provider: "example",
  model: "model-1",
  version: "2026-11",
  category: "implementacion",
  tasks: 12,
  nEff: 9.456,
  mean: 0.82345,
  lcb: 0.6,
  reliability: 0.9166,
  medianDurationS: 754,
  medianQuota: { semana: 2.5 },
  averageComplexity: 2.333,
  contradictions: 1,
  sources: ["usuario"],
  operationalFailures: 3,
  ...overrides,
});

describe("statCells", () => {
  it("formats a scored row in column order with Spanish decimals", () => {
    const cells = statCells(stat());
    expect(cells).toHaveLength(STAT_COLUMNS.length);
    expect(cells).toEqual([
      "example",
      "model-1",
      "2026-11",
      "implementacion",
      "12",
      "9,46",
      "0,823",
      "0,6",
      "0,917",
      "2,33",
      "1",
      "3",
      "12 min 34 s",
    ]);
  });

  it("renders the fixed operational-only row with dashes for nulls", () => {
    const cells = statCells(
      stat({
        version: null,
        tasks: 0,
        nEff: 0,
        mean: 0.5,
        lcb: 0.025,
        reliability: null,
        medianDurationS: null,
        medianQuota: {},
        averageComplexity: null,
        contradictions: 0,
        sources: [],
        operationalFailures: 4,
      }),
    );
    expect(cells.slice(2)).toEqual([
      "—",
      "implementacion",
      "0",
      "0",
      "0,5",
      "0,025",
      "—",
      "—",
      "0",
      "4",
      "—",
    ]);
  });
});

describe("statKey", () => {
  it("distinguishes rows that only differ in version", () => {
    expect(statKey(stat())).not.toBe(statKey(stat({ version: null })));
  });
});

describe("filters", () => {
  it("lists distinct sorted values per filter", () => {
    const rows = [
      stat({ provider: "zeta", model: "b", category: "revision" }),
      stat({ provider: "alfa", model: "a", category: "revision" }),
      stat({ provider: "zeta", model: "a", category: "exploracion" }),
    ];
    expect(filterOptions(rows)).toEqual({
      provider: ["alfa", "zeta"],
      model: ["a", "b"],
      category: ["exploracion", "revision"],
    });
  });

  it("sets and clears a filter without mutating the previous one", () => {
    const empty = {};
    const byProvider = withFilter(empty, "provider", "example");
    expect(empty).toEqual({});
    expect(byProvider).toEqual({ provider: "example" });
    expect(isUnfiltered(byProvider)).toBe(false);
    const cleared = withFilter(byProvider, "provider", "");
    expect(cleared).toEqual({});
    expect(isUnfiltered(cleared)).toBe(true);
  });
});
