import { API_ROOT, api } from "./client";
import type { Frame } from "./types";

export type SocketStatus = "connecting" | "open" | "reconnecting" | "closed";

export type SequenceStep = "duplicate" | "next" | "gap";

export interface SocketHandlers {
  open(): void;
  message(data: string): void;
  close(): void;
}

export interface Closable {
  close(): void;
}

export type SocketTransport = (
  url: string,
  handlers: SocketHandlers,
) => Closable;

export interface RunSocketOptions {
  runId: string;
  resync(): Promise<number | null>;
  onFrame(frame: Frame): void;
  onStatus(status: SocketStatus): void;
  transport?: SocketTransport;
  page?: () => URL;
  ticket?: () => Promise<string>;
}

const BASE_DELAY_MS = 500;
const MAX_DELAY_MS = 10_000;

export function sequenceStep(lastApplied: number, seq: number): SequenceStep {
  if (seq <= lastApplied) {
    return "duplicate";
  }
  return seq === lastApplied + 1 ? "next" : "gap";
}

export function reconnectDelay(attempt: number): number {
  return Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** attempt);
}

export function runSocketUrl(
  runId: string,
  after: number,
  ticket: string,
  page: URL,
): string {
  const url = new URL(
    `${API_ROOT}/runs/${encodeURIComponent(runId)}/ws?after=${after}&ticket=${encodeURIComponent(ticket)}`,
    page,
  );
  url.protocol = page.protocol === "https:" ? "wss:" : "ws:";
  return url.toString();
}

const webSocketTransport: SocketTransport = (url, handlers) => {
  const socket = new WebSocket(url);
  socket.onopen = () => handlers.open();
  socket.onmessage = (message) => handlers.message(String(message.data));
  socket.onclose = () => handlers.close();
  return {
    close: () => {
      socket.onopen = null;
      socket.onmessage = null;
      socket.onclose = null;
      socket.close();
    },
  };
};

export function connectRunSocket({
  runId,
  resync,
  onFrame,
  onStatus,
  transport = webSocketTransport,
  page = () => new URL(window.location.href),
  ticket = api.socketTicket,
}: RunSocketOptions): Closable {
  let cursor = 0;
  let attempt = 0;
  let socket: Closable | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;

  const stop = () => {
    if (stopped) {
      return;
    }
    stopped = true;
    clearTimeout(timer);
    socket?.close();
    socket = null;
    onStatus("closed");
  };

  const retry = (next: () => void) => {
    onStatus("reconnecting");
    timer = setTimeout(next, reconnectDelay(attempt));
    attempt += 1;
  };

  const synchronize = async () => {
    let resumeAfter: number | null;
    try {
      resumeAfter = await resync();
    } catch {
      if (!stopped) {
        retry(synchronize);
      }
      return;
    }
    if (stopped) {
      return;
    }
    if (resumeAfter === null) {
      stop();
      return;
    }
    cursor = resumeAfter;
    await connect();
  };

  const connect = async () => {
    let issued: string;
    try {
      issued = await ticket();
    } catch {
      if (!stopped) {
        retry(synchronize);
      }
      return;
    }
    if (stopped) {
      return;
    }
    let opened = false;
    const current = transport(runSocketUrl(runId, cursor, issued, page()), {
      open: () => {
        opened = true;
        attempt = 0;
        onStatus("open");
      },
      message: (data) => {
        const frame = JSON.parse(data) as Frame;
        const step = sequenceStep(cursor, frame.seq);
        if (step === "gap") {
          current.close();
          socket = null;
          retry(connect);
        }
        if (step !== "next") {
          return;
        }
        cursor = frame.seq;
        onFrame(frame);
      },
      close: () => {
        socket = null;
        retry(opened ? connect : synchronize);
      },
    });
    socket = current;
  };

  onStatus("connecting");
  void synchronize();
  return { close: stop };
}
