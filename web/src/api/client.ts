import type {
  Capabilities,
  ErrorBody,
  ErrorCode,
  Frame,
  Provider,
} from "./types";

const API_ROOT = "/api/v1";

export class ApiError extends Error {
  readonly status: number;
  readonly code: ErrorCode;

  constructor(status: number, code: ErrorCode, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export async function request<T>(
  path: string,
  init: RequestInit = {},
): Promise<T> {
  const response = await fetch(`${API_ROOT}${path}`, {
    credentials: "same-origin",
    ...init,
  });
  if (!response.ok) {
    const body = (await response.json().catch(() => null)) as ErrorBody | null;
    throw new ApiError(
      response.status,
      body?.error.code ?? "internal_error",
      body?.error.message ?? "Error inesperado del servidor.",
    );
  }
  if (response.status === 204) {
    return undefined as T;
  }
  return (await response.json()) as T;
}

export function runSocketUrl(runId: string, after: number, page: URL): string {
  const url = new URL(
    `${API_ROOT}/runs/${encodeURIComponent(runId)}/ws?after=${after}`,
    page,
  );
  url.protocol = page.protocol === "https:" ? "wss:" : "ws:";
  return url.toString();
}

export function openRunSocket(
  runId: string,
  after: number,
  onFrame: (frame: Frame) => void,
): WebSocket {
  const socket = new WebSocket(
    runSocketUrl(runId, after, new URL(window.location.href)),
  );
  socket.addEventListener("message", (message) =>
    onFrame(JSON.parse(message.data) as Frame),
  );
  return socket;
}

export const api = {
  capabilities: () => request<Capabilities>("/capabilities"),
  providers: () => request<{ providers: Provider[] }>("/providers"),
};
