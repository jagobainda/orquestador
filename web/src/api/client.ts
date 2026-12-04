import type {
  ActiveRun,
  Answer,
  Capabilities,
  ErrorBody,
  ErrorCode,
  EventPage,
  ImportPreview,
  OrchestratorModels,
  Project,
  Provider,
  Run,
  RunSnapshot,
  RunStart,
  Stat,
  StatsFilter,
} from "./types";

export const API_ROOT = "/api/v1";

const SESSION_KEY = "orq-session";
const SESSION_FRAGMENT = "#session=";

type ApiInit = Omit<RequestInit, "headers"> & {
  headers?: Record<string, string>;
};

export class ApiError extends Error {
  readonly status: number;
  readonly code: ErrorCode;

  constructor(status: number, code: ErrorCode, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export function isApiError(
  error: unknown,
  code?: ErrorCode,
): error is ApiError {
  return (
    error instanceof ApiError && (code === undefined || error.code === code)
  );
}

export function adoptLaunchSession(): void {
  if (location.hash.startsWith(SESSION_FRAGMENT)) {
    sessionStorage.setItem(
      SESSION_KEY,
      location.hash.slice(SESSION_FRAGMENT.length),
    );
    history.replaceState(null, "", location.pathname + location.search);
  }
}

async function send(path: string, init: ApiInit = {}): Promise<Response> {
  const response = await fetch(`${API_ROOT}${path}`, {
    ...init,
    headers: {
      ...init.headers,
      "X-Orq-Session": sessionStorage.getItem(SESSION_KEY) ?? "",
    },
  });
  if (!response.ok) {
    const body = (await response.json().catch(() => null)) as ErrorBody | null;
    throw new ApiError(
      response.status,
      body?.error.code ?? "internal_error",
      body?.error.message ?? "Error inesperado del servidor.",
    );
  }
  return response;
}

export async function request<T>(path: string, init: ApiInit = {}): Promise<T> {
  const response = await send(path, init);
  if (response.status === 204) {
    return undefined as T;
  }
  return (await response.json()) as T;
}

function json(
  method: string,
  body: unknown,
  headers: Record<string, string> = {},
): ApiInit {
  return {
    method,
    headers: { "Content-Type": "application/json", ...headers },
    body: JSON.stringify(body),
  };
}

async function withEtag<T>(
  response: Promise<Response>,
): Promise<T & { etag: string }> {
  const resolved = await response;
  const body = (await resolved.json()) as T;
  return { ...body, etag: resolved.headers.get("ETag") ?? "" };
}

function statsPath(filter: StatsFilter): string {
  const query = new URLSearchParams(
    Object.entries(filter).flatMap(([key, value]) =>
      value === undefined ? [] : [[key, value]],
    ),
  ).toString();
  return query === "" ? "/stats" : `/stats?${query}`;
}

const runPath = (runId: string) => `/runs/${encodeURIComponent(runId)}`;

export const api = {
  capabilities: () => request<Capabilities>("/capabilities"),
  activeRuns: () => request<{ activeRuns: ActiveRun[] }>("/active-runs"),
  orchestratorModels: () => request<OrchestratorModels>("/orchestrator-models"),
  socketTicket: async () =>
    (await request<{ ticket: string }>("/ws-tickets", { method: "POST" }))
      .ticket,
  projects: () => request<{ projects: Project[] }>("/projects"),
  openProject: (path: string) =>
    request<{ project: Project }>("/projects", json("POST", { path })),
  pickProject: () =>
    request<{ project: Project | null }>("/projects/pick", { method: "POST" }),
  runs: (projectId: string) =>
    request<{ runs: Run[] }>(`/projects/${encodeURIComponent(projectId)}/runs`),
  startRun: (start: RunStart) =>
    request<{ run: Run }>("/runs", json("POST", start)),
  run: (runId: string) => request<RunSnapshot>(runPath(runId)),
  events: (runId: string, after: number, limit: number) =>
    request<EventPage>(
      `${runPath(runId)}/events?after=${after}&limit=${limit}`,
    ),
  sendMessage: (runId: string, messageId: string, text: string) =>
    request<{ messageId: string }>(
      `${runPath(runId)}/messages`,
      json("POST", { messageId, text }),
    ),
  stopRun: (runId: string) =>
    request<{ state: "stopping" }>(
      `${runPath(runId)}/stop`,
      json("POST", { confirmed: true }),
    ),
  pauseRun: (runId: string) =>
    request<{ state: "paused" }>(`${runPath(runId)}/pause`, { method: "POST" }),
  resumeRun: (runId: string) =>
    request<{ state: "running" | "awaiting_input" }>(
      `${runPath(runId)}/resume`,
      { method: "POST" },
    ),
  answer: (runId: string, interactionId: string, answer: Answer) =>
    request<void>(
      `${runPath(runId)}/interactions/${encodeURIComponent(interactionId)}/answer`,
      json("POST", answer),
    ),
  providers: () => withEtag<{ providers: Provider[] }>(send("/providers")),
  setProviderEnabled: (providerId: string, etag: string, enabled: boolean) =>
    withEtag<{ provider: Provider }>(
      send(
        `/providers/${encodeURIComponent(providerId)}`,
        json("PATCH", { enabled }, { "If-Match": etag }),
      ),
    ),
  stats: (filter: StatsFilter = {}) =>
    request<{ rows: Stat[] }>(statsPath(filter)),
  exportData: async () => (await send("/data/export")).blob(),
  previewImport: (archive: Blob) =>
    request<ImportPreview>("/data/import/preview", {
      method: "POST",
      headers: { "Content-Type": "application/zip" },
      body: archive,
    }),
  commitImport: (importId: string) =>
    request<void>(
      `/data/import/${encodeURIComponent(importId)}/commit`,
      json("POST", { confirmed: true }),
    ),
};
