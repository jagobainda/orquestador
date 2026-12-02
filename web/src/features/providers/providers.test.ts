import { describe, expect, it } from "vitest";

import { ApiError } from "../../api/client";
import type { Provider, ProviderQuota } from "../../api/types";
import {
  observationText,
  quotaText,
  replaceProvider,
  toggleFailure,
} from "./providers";

const quota = (overrides: Partial<ProviderQuota> = {}): ProviderQuota => ({
  budgetId: "semana",
  remainingPct: null,
  blocked: false,
  observedAt: null,
  source: null,
  ...overrides,
});

const provider = (id: string, enabled: boolean): Provider => ({
  id,
  name: id,
  color: "#336699",
  icon: "",
  enabled,
  verification: "verificado",
  canEnable: true,
  disabledReason: null,
  quotas: [],
});

describe("quotaText", () => {
  it("describes unobserved, remaining and blocked budgets", () => {
    expect(quotaText(quota())).toBe("semana: sin observación");
    expect(quotaText(quota({ remainingPct: 42.25 }))).toBe(
      "semana: 42,3 % restante",
    );
    expect(quotaText(quota({ remainingPct: 0, blocked: true }))).toBe(
      "semana: bloqueada, 0 % restante",
    );
  });
});

describe("observationText", () => {
  it("shows the observation time and source when present", () => {
    expect(observationText(quota())).toBeNull();
    expect(
      observationText(quota({ observedAt: "2026-12-02T18:05:00Z" }), "UTC"),
    ).toBe("observada el 2/12/26, 18:05");
    expect(
      observationText(
        quota({ observedAt: "2026-12-02T18:05:00Z", source: "cli" }),
        "UTC",
      ),
    ).toBe("observada el 2/12/26, 18:05 (cli)");
  });
});

describe("replaceProvider", () => {
  it("replaces only the updated provider and keeps the order", () => {
    const list = [provider("a", true), provider("b", true)];
    const updated = provider("b", false);
    expect(replaceProvider(list, updated)).toEqual([list[0], updated]);
  });
});

describe("toggleFailure", () => {
  it("reloads on a stale or missing revision", () => {
    for (const error of [
      new ApiError(409, "revision_conflict", "La configuración ha cambiado."),
      new ApiError(428, "revision_required", "Falta la revisión."),
    ]) {
      const failure = toggleFailure(error);
      expect(failure.reload).toBe(true);
      expect(failure.message).toContain("Se ha recargado la lista");
    }
  });

  it("shows other errors without reloading", () => {
    expect(
      toggleFailure(
        new ApiError(
          422,
          "provider_unverified",
          "El proveedor no está verificado.",
        ),
      ),
    ).toEqual({ reload: false, message: "El proveedor no está verificado." });
    expect(toggleFailure(new TypeError("fetch"))).toEqual({
      reload: false,
      message: "No se pudo contactar con el servidor.",
    });
  });
});
