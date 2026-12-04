import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  ApiError,
  adoptLaunchSession,
  api,
  isApiError,
  request,
} from "./client";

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

describe("request", () => {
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
    const failure = await request("/providers").catch(
      (error: unknown) => error,
    );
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
    const failure = await api.projects().catch((error: unknown) => error);
    expect(isApiError(failure)).toBe(true);
    expect(isApiError(failure, "authentication_required")).toBe(true);
    expect(isApiError(failure, "host_busy")).toBe(false);
    expect(isApiError(new Error("x"))).toBe(false);
  });

  it("falls back to a safe internal error without a JSON body", async () => {
    stubFetch(() => new Response("fallo", { status: 502 }));
    await expect(api.capabilities()).rejects.toMatchObject({
      status: 502,
      code: "internal_error",
      message: "Error inesperado del servidor.",
    });
  });

  it("returns undefined for empty responses", async () => {
    stubFetch(() => new Response(null, { status: 204 }));
    await expect(
      api.answer("run-1", "int-1", {
        kind: "permission",
        decision: "allow",
        remember: false,
      }),
    ).resolves.toBeUndefined();
  });
});

describe("api", () => {
  beforeEach(() => {
    stubSession([["orq-session", "s-1"]]);
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("sends an empty session header when the tab has no secret", async () => {
    stubSession([]);
    const fetchMock = stubFetch(() => Response.json({ projects: [] }));
    await api.projects();
    expect(fetchMock.mock.calls[0][1]?.headers).toEqual({
      "X-Orq-Session": "",
    });
  });

  it("requests a socket ticket with the session header", async () => {
    const fetchMock = stubFetch(() => Response.json({ ticket: "t-1" }));
    await expect(api.socketTicket()).resolves.toBe("t-1");
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/v1/ws-tickets");
    expect(init).toEqual({
      method: "POST",
      headers: { "X-Orq-Session": "s-1" },
    });
  });

  it("sends JSON mutations to the versioned same-origin paths", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({ messageId: "m-1" }, { status: 202 }),
    );
    await api.sendMessage("run 1", "m-1", "Hola");
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/v1/runs/run%201/messages");
    expect(init).toEqual({
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Orq-Session": "s-1" },
      body: JSON.stringify({ messageId: "m-1", text: "Hola" }),
    });
  });

  it("starts a run with the chosen orchestrator model", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({ run: { id: "r-1" } }, { status: 201 }),
    );
    await api.startRun({ projectId: "p-1", prompt: "Hola", model: "m-1" });
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/v1/runs");
    expect(init?.body).toBe(
      JSON.stringify({ projectId: "p-1", prompt: "Hola", model: "m-1" }),
    );
  });

  it("lists active runs and orchestrator models", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({ activeRuns: [], models: [], defaultModel: null }),
    );
    await api.activeRuns();
    await api.orchestratorModels();
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      "/api/v1/active-runs",
      "/api/v1/orchestrator-models",
    ]);
  });

  it("requests event pages with cursor and limit", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({ events: [], next: 7, hasMore: false }),
    );
    await expect(api.events("r", 7, 500)).resolves.toEqual({
      events: [],
      next: 7,
      hasMore: false,
    });
    expect(fetchMock.mock.calls[0][0]).toBe(
      "/api/v1/runs/r/events?after=7&limit=500",
    );
  });

  it("returns the provider list with its revision", async () => {
    stubFetch(() =>
      Response.json({ providers: [] }, { headers: { ETag: '"27ce"' } }),
    );
    await expect(api.providers()).resolves.toEqual({
      providers: [],
      etag: '"27ce"',
    });
  });

  it("patches a provider with If-Match and returns the new revision", async () => {
    const fetchMock = stubFetch(() =>
      Response.json(
        { provider: { id: "example" } },
        { headers: { ETag: '"28"' } },
      ),
    );
    await expect(
      api.setProviderEnabled("example", '"27ce"', false),
    ).resolves.toEqual({ provider: { id: "example" }, etag: '"28"' });
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("/api/v1/providers/example");
    expect(init).toMatchObject({
      method: "PATCH",
      headers: { "Content-Type": "application/json", "If-Match": '"27ce"' },
      body: '{"enabled":false}',
    });
  });

  it("builds the stats query from present filters only", async () => {
    const fetchMock = stubFetch(() => Response.json({ rows: [] }));
    await api.stats();
    await api.stats({ provider: "claude", category: "frontend" });
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      "/api/v1/stats",
      "/api/v1/stats?provider=claude&category=frontend",
    ]);
  });

  it("uploads import archives as zip bytes", async () => {
    const fetchMock = stubFetch(() =>
      Response.json({
        importId: "i-1",
        willReplace: true,
        sqliteUserVersion: 3,
      }),
    );
    const archive = new Blob([new Uint8Array([80, 75])]);
    await api.previewImport(archive);
    expect(fetchMock.mock.calls[0][1]).toMatchObject({
      method: "POST",
      headers: { "Content-Type": "application/zip" },
      body: archive,
    });
  });

  it("confirms stop and import commit explicitly", async () => {
    const fetchMock = stubFetch(() => new Response(null, { status: 204 }));
    await api.commitImport("i-1");
    await api.stopRun("r");
    expect(
      fetchMock.mock.calls.map(([url, init]) => [url, init?.body]),
    ).toEqual([
      ["/api/v1/data/import/i-1/commit", '{"confirmed":true}'],
      ["/api/v1/runs/r/stop", '{"confirmed":true}'],
    ]);
  });

  it.each([
    ["pause", "paused", api.pauseRun],
    ["resume", "running", api.resumeRun],
  ] as const)(
    "sends %s with an empty body and a session header",
    async (action, state, send) => {
      const fetchMock = stubFetch(() =>
        Response.json({ state }, { status: 202 }),
      );
      await expect(send("run 1")).resolves.toEqual({ state });
      expect(fetchMock).toHaveBeenCalledWith(`/api/v1/runs/run%201/${action}`, {
        method: "POST",
        headers: { "X-Orq-Session": "s-1" },
      });
    },
  );

  it.each([
    ["run_inactive", "La ejecución no está activa.", () => api.pauseRun("r")],
    [
      "run_not_paused",
      "El orquestador no está en pausa.",
      () => api.resumeRun("r"),
    ],
    [
      "run_paused",
      "El orquestador está en pausa. Reanúdalo para continuar.",
      () => api.sendMessage("r", "m", "Hola"),
    ],
    [
      "run_paused",
      "El orquestador está en pausa. Reanúdalo para continuar.",
      () => api.answer("r", "i", { kind: "question", dismiss: true }),
    ],
  ] as const)(
    "preserves the server message for %s",
    async (code, message, send) => {
      stubFetch(() => errorResponse(409, code, message));
      const error = await send().catch((failure: unknown) => failure);
      expect(isApiError(error, code)).toBe(true);
      expect(error).toMatchObject({ status: 409, code, message });
    },
  );
});
