import { describe, expect, it } from "vitest";

import { ApiError } from "../../api/client";
import type { ImportPreview } from "../../api/types";
import {
  exportFileName,
  importReducer,
  initialImport,
  type ImportAction,
  type ImportFlow,
} from "./importFlow";

const preview: ImportPreview = {
  importId: "55555555-5555-4555-8555-555555555555",
  willReplace: true,
  sqliteUserVersion: 3,
};

const run = (...actions: ImportAction[]): ImportFlow =>
  actions.reduce(importReducer, initialImport);

const ready = (): ImportAction[] => [
  { type: "selected", fileName: "datos.zip" },
  { type: "previewed", preview },
];

const errorOf = (flow: ImportFlow) => ("error" in flow ? flow.error : null);

describe("importReducer", () => {
  it("goes from file selection through preview to a confirmed import", () => {
    expect(run({ type: "selected", fileName: "datos.zip" })).toEqual({
      step: "previewing",
      fileName: "datos.zip",
    });
    expect(run(...ready())).toEqual({
      step: "ready",
      fileName: "datos.zip",
      preview,
      error: null,
    });
    expect(run(...ready(), { type: "confirmed" }).step).toBe("committing");
    expect(
      run(...ready(), { type: "confirmed" }, { type: "committed" }),
    ).toEqual({ step: "done" });
  });

  it("cancels a preview without committing", () => {
    expect(run(...ready(), { type: "canceled" })).toEqual(initialImport);
    expect(
      run(...ready(), { type: "canceled" }, { type: "confirmed" }),
    ).toEqual(initialImport);
  });

  it("ignores out of order results", () => {
    expect(run({ type: "previewed", preview })).toEqual(initialImport);
    expect(run({ type: "committed" })).toEqual(initialImport);
    expect(run(...ready(), { type: "committed" }).step).toBe("ready");
    expect(
      run(...ready(), { type: "confirmed" }, { type: "canceled" }).step,
    ).toBe("committing");
  });

  it("restarts with a readable message when the preview is stale", () => {
    const flow = run(
      ...ready(),
      { type: "confirmed" },
      {
        type: "failed",
        error: new ApiError(409, "import_stale", "Caducada."),
      },
    );
    expect(flow.step).toBe("idle");
    expect(errorOf(flow)).toBe(
      "La vista previa ha caducado o los datos han cambiado desde entonces. Elige de nuevo el archivo.",
    );
  });

  it("keeps the preview when a run is active at commit time", () => {
    const flow = run(
      ...ready(),
      { type: "confirmed" },
      { type: "failed", error: new ApiError(409, "host_busy", "Ocupado.") },
    );
    expect(flow.step).toBe("ready");
    expect(errorOf(flow)).toContain("Hay una ejecución activa");
    expect(run(...ready(), { type: "confirmed" }).step).toBe("committing");
  });

  it("explains rejected archives", () => {
    const invalid = run(
      { type: "selected", fileName: "malo.zip" },
      {
        type: "failed",
        error: new ApiError(422, "invalid_data", "Falta manifest.json."),
      },
    );
    expect(invalid).toEqual({
      step: "idle",
      error: "No se puede importar el archivo. Falta manifest.json.",
    });
    const tooLarge = run(
      { type: "selected", fileName: "enorme.zip" },
      { type: "failed", error: new ApiError(413, "body_too_large", "Grande.") },
    );
    expect(errorOf(tooLarge)).toBe(
      "El archivo supera el tamaño máximo de 100 MiB.",
    );
    const offline = run(
      { type: "selected", fileName: "datos.zip" },
      { type: "failed", error: new TypeError("fetch") },
    );
    expect(errorOf(offline)).toBe("No se pudo contactar con el servidor.");
  });

  it("clears a previous error when a new preview succeeds", () => {
    const flow = run(
      { type: "selected", fileName: "malo.zip" },
      { type: "failed", error: new ApiError(422, "invalid_data", "Mal.") },
      ...ready(),
    );
    expect(errorOf(flow)).toBeNull();
  });
});

describe("exportFileName", () => {
  it("names the archive after the UTC export date", () => {
    expect(exportFileName(new Date("2026-12-02T23:30:00Z"))).toBe(
      "orquestador-datos-2026-12-02.zip",
    );
  });
});
