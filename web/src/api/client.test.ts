import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError, adoptLaunchSession, api, isApiError } from "./client";

function stubSession(entries: [string, string][]) {
  const stored = new Map(entries);
  vi.stubGlobal("sessionStorage", {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
  });
  return stored;
}

function stubFetch(response: () => Response) {
  const fetchMock = vi.fn<
    (input: string, init?: RequestInit) => Promise<Response>
  >(async () => response());
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

function errorResponse(status: number, code: string, message: string) {
  return Response.json({ error: { code, message } }, { status });
}

describe("adoptLaunchSession", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("moves the launch secret from the fragment to session storage", () => {
    const stored = stubSession([]);
    const replaceState = vi.fn();
    vi.stubGlobal("history", { replaceState });
    vi.stubGlobal("location", {
      hash: "#session=abc123",
      pathname: "/",
      search: "",
    });
    adoptLaunchSession();
    expect(stored.get("orq-session")).toBe("abc123");
    expect(replaceState).toHaveBeenCalledWith(null, "", "/");
  });

  it("keeps the stored secret when the page has no launch fragment", () => {
    const stored = stubSession([["orq-session", "abc123"]]);
    const replaceState = vi.fn();
    vi.stubGlobal("history", { replaceState });
    vi.stubGlobal("location", { hash: "", pathname: "/", search: "" });
    adoptLaunchSession();
    expect(stored.get("orq-session")).toBe("abc123");
    expect(replaceState).not.toHaveBeenCalled();
  });
});

describe("api", () => {
  beforeEach(() => {
    stubSession([["orq-session", "s-1"]]);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("parses the contract error envelope", async () => {
    stubFetch(() =>
      errorResponse(409, "revision_conflict", "La configuración ha cambiado."),
    );
    const failure = await api
      .setProviderEnabled("example", '"27ce"', false)
      .catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(ApiError);
    expect(failure).toMatchObject({
      status: 409,
      code: "revision_conflict",
      message: "La configuración ha cambiado.",
    });
  });

  it("narrows errors by contract code", async () => {
    stubFetch(() =>
      errorResponse(401, "authentication_required", "Sesión no válida."),
    );
    const failure = await api.providers().catch((error: unknown) => error);
    expect(isApiError(failure)).toBe(true);
    expect(isApiError(failure, "authentication_required")).toBe(true);
    expect(isApiError(failure, "revision_conflict")).toBe(false);
    expect(isApiError(new Error("x"))).toBe(false);
  });

  it("falls back to a safe internal error without a JSON body", async () => {
    stubFetch(() => new Response("fallo", { status: 502 }));
    await expect(api.providers()).rejects.toMatchObject({
      status: 502,
      code: "internal_error",
      message: "Error inesperado del servidor.",
    });
  });

  it("sends an empty session header when the tab has no secret", async () => {
    stubSession([]);
    const fetchMock = stubFetch(() => Response.json({ providers: [] }));
    await api.providers();
    expect(fetchMock.mock.calls[0][1]?.headers).toEqual({
      "X-Orq-Session": "",
    });
  });

  it("returns the provider list with its revision", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({ providers: [] }, { headers: { ETag: '"27ce"' } }),
    );
    await expect(api.providers()).resolves.toEqual({
      providers: [],
      etag: '"27ce"',
    });
    expect(fetchMock.mock.calls[0]).toEqual([
      "/api/v1/providers",
      { headers: { "X-Orq-Session": "s-1" } },
    ]);
  });

  it("patches a provider with If-Match and returns the new revision", async () => {
    const fetchMock = stubFetch(() =>
      Response.json(
        { provider: { id: "example" } },
        { headers: { ETag: '"28"' } },
      ),
    );
    await expect(
      api.setProviderEnabled("example provider", '"27ce"', false),
    ).resolves.toEqual({ provider: { id: "example" }, etag: '"28"' });
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/v1/providers/example%20provider");
    expect(init).toEqual({
      method: "PATCH",
      headers: {
        "Content-Type": "application/json",
        "If-Match": '"27ce"',
        "X-Orq-Session": "s-1",
      },
      body: '{"enabled":false}',
    });
  });
});
