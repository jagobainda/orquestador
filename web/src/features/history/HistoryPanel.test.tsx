import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";

import { AppContext } from "../../app/AppContext";
import { initialAppState } from "../../app/runState";
import { HistoryPanel, StatsTable } from "./HistoryPanel";

describe("HistoryPanel", () => {
  it("renders the filters and a loading state before the first response", () => {
    const html = renderToStaticMarkup(
      <AppContext
        value={{
          state: initialAppState,
          selectProject: () => undefined,
          openRun: () => undefined,
          notifyError: () => undefined,
        }}
      >
        <HistoryPanel />
      </AppContext>,
    );
    expect(html).toContain("Histórico");
    expect(html.match(/<select/g)).toHaveLength(3);
    expect(html).toContain("Todas las categorías");
    expect(html).toContain("Cargando estadísticas…");
  });

  it("renders a read-only table with row headers and the explanatory note", () => {
    const html = renderToStaticMarkup(
      <StatsTable
        rows={[
          {
            provider: "example",
            model: "model-1",
            version: null,
            category: "revision",
            tasks: 3,
            nEff: 2.5,
            mean: 0.75,
            lcb: 0.4,
            reliability: null,
            medianDurationS: 42,
            medianQuota: {},
            averageComplexity: null,
            contradictions: 0,
            sources: [],
            operationalFailures: 0,
          },
        ]}
      />,
    );
    expect(html).toContain('role="region"');
    expect(html).toContain('tabindex="0"');
    expect(html.match(/scope="col"/g)).toHaveLength(13);
    expect(html).toContain('<th scope="row"');
    expect(html).toContain("0,75");
    expect(html).toContain("42 s");
    expect(html).toContain("cota inferior al 95 %");
    expect(html).not.toMatch(/<(input|button|textarea)\b/);
  });

  it("explains an empty result", () => {
    expect(renderToStaticMarkup(<StatsTable rows={[]} />)).toContain(
      "No hay estadísticas que coincidan.",
    );
  });
});
