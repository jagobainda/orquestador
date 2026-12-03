import { describe, expect, it } from "vitest";

import { sectionFromHash } from "./navigation";

describe("sectionFromHash", () => {
  it("reads a known section from the URL fragment", () => {
    expect(sectionFromHash("#proveedores")).toBe("proveedores");
    expect(sectionFromHash("#datos")).toBe("datos");
  });

  it("falls back to the conversation for any other fragment", () => {
    expect(sectionFromHash("")).toBe("conversacion");
    expect(sectionFromHash("#session=abc123")).toBe("conversacion");
    expect(sectionFromHash("#constructor")).toBe("conversacion");
  });
});
