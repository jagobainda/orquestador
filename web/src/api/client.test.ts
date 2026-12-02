import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError, request, runSocketUrl } from "./client";

describe("runSocketUrl", () => {
  it("targets the same origin with the ws scheme and cursor", () => {
    expect(
      runSocketUrl("abc", 18, new URL("http://127.0.0.1:4317/proyectos")),
    ).toBe("ws://127.0.0.1:4317/api/v1/runs/abc/ws?after=18");
  });
});

describe("request", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("parses the contract error envelope", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        Response.json(
          {
            error: {
              code: "revision_conflict",
              message: "La configuración ha cambiado.",
            },
          },
          { status: 409 },
        ),
      ),
    );
    const failure = await request("/providers").catch(
      (error: unknown) => error,
    );
    expect(failure).toBeInstanceOf(ApiError);
    expect(failure).toMatchObject({ status: 409, code: "revision_conflict" });
  });

  it("returns undefined for empty responses", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(null, { status: 204 })),
    );
    await expect(request("/runs/x/stop")).resolves.toBeUndefined();
  });
});
