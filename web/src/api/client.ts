import type { ErrorBody, ErrorCode, Provider } from "./types";

const API_ROOT = "/api/v1";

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

export const api = {
  providers: () => withEtag<{ providers: Provider[] }>(send("/providers")),
  setProviderEnabled: (providerId: string, etag: string, enabled: boolean) =>
    withEtag<{ provider: Provider }>(
      send(
        `/providers/${encodeURIComponent(providerId)}`,
        json("PATCH", { enabled }, { "If-Match": etag }),
      ),
    ),
};
