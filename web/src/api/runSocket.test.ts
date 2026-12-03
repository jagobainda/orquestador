import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  connectRunSocket,
  reconnectDelay,
  runSocketUrl,
  sequenceStep,
  type SocketHandlers,
  type SocketStatus,
} from "./runSocket";
import type { Frame } from "./types";

class FakeSocket {
  closed = false;

  constructor(
    readonly url: string,
    private readonly handlers: SocketHandlers,
  ) {}

  close() {
    this.closed = true;
  }

  open() {
    if (!this.closed) this.handlers.open();
  }

  send(seq: number) {
    const frame: Frame = {
      seq,
      type: "interaction.closed",
      data: { id: `i-${seq}`, outcome: "answered" },
    };
    if (!this.closed) this.handlers.message(JSON.stringify(frame));
  }

  drop() {
    if (!this.closed) this.handlers.close();
  }
}

const PAGE = new URL("http://127.0.0.1:4317/");

function setup(
  resync: () => Promise<number | null>,
  ticket: () => Promise<string> = async () => "t-1",
) {
  const sockets: FakeSocket[] = [];
  const seqs: number[] = [];
  const statuses: SocketStatus[] = [];
  const resyncMock = vi.fn(resync);
  const ticketMock = vi.fn(ticket);
  const connection = connectRunSocket({
    runId: "run-1",
    resync: resyncMock,
    onFrame: (frame) => seqs.push(frame.seq),
    onStatus: (status) => statuses.push(status),
    transport: (url, handlers) => {
      const socket = new FakeSocket(url, handlers);
      sockets.push(socket);
      return socket;
    },
    page: () => PAGE,
    ticket: ticketMock,
  });
  const cursorOf = (socket: FakeSocket) =>
    Number(new URL(socket.url).searchParams.get("after"));
  return {
    sockets,
    seqs,
    statuses,
    resync: resyncMock,
    ticket: ticketMock,
    connection,
    cursorOf,
  };
}

describe("sequenceStep", () => {
  it("classifies duplicates, the next frame and gaps", () => {
    expect(sequenceStep(5, 5)).toBe("duplicate");
    expect(sequenceStep(5, 3)).toBe("duplicate");
    expect(sequenceStep(5, 6)).toBe("next");
    expect(sequenceStep(5, 7)).toBe("gap");
  });
});

describe("reconnectDelay", () => {
  it("grows exponentially up to a cap", () => {
    expect([0, 1, 2, 3, 4, 5, 10].map(reconnectDelay)).toEqual([
      500, 1000, 2000, 4000, 8000, 10_000, 10_000,
    ]);
  });
});

describe("runSocketUrl", () => {
  it("targets the same origin with the ws scheme, cursor and ticket", () => {
    expect(
      runSocketUrl(
        "abc",
        18,
        "t 1",
        new URL("http://127.0.0.1:4317/proyectos"),
      ),
    ).toBe("ws://127.0.0.1:4317/api/v1/runs/abc/ws?after=18&ticket=t%201");
  });
});

describe("connectRunSocket", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("hydrates first and connects after the resynchronized cursor", async () => {
    const { sockets, statuses, resync, cursorOf } = setup(async () => 18);
    await vi.advanceTimersByTimeAsync(0);
    expect(resync).toHaveBeenCalledTimes(1);
    expect(sockets).toHaveLength(1);
    expect(sockets[0].url).toBe(
      "ws://127.0.0.1:4317/api/v1/runs/run-1/ws?after=18&ticket=t-1",
    );
    sockets[0].open();
    expect(cursorOf(sockets[0])).toBe(18);
    expect(statuses).toEqual(["connecting", "open"]);
  });

  it("delivers frames in order and ignores duplicates", async () => {
    const { sockets, seqs } = setup(async () => 2);
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].open();
    [1, 2, 3, 3, 4, 2, 5].forEach((seq) => sockets[0].send(seq));
    expect(seqs).toEqual([3, 4, 5]);
  });

  it("replays from the last applied sequence when it detects a gap", async () => {
    const { sockets, seqs, resync, statuses, cursorOf } = setup(async () => 0);
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].open();
    sockets[0].send(1);
    sockets[0].send(3);
    sockets[0].send(4);
    expect(sockets[0].closed).toBe(true);
    expect(seqs).toEqual([1]);
    expect(statuses.at(-1)).toBe("reconnecting");
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(sockets).toHaveLength(2);
    expect(cursorOf(sockets[1])).toBe(1);
    sockets[1].open();
    [2, 3, 4].forEach((seq) => sockets[1].send(seq));
    expect(seqs).toEqual([1, 2, 3, 4]);
    expect(resync).toHaveBeenCalledTimes(1);
  });

  it("reconnects with capped backoff and resumes from the cursor", async () => {
    const { sockets, seqs, resync, cursorOf } = setup(async () => 10);
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].open();
    sockets[0].send(11);
    sockets[0].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0) - 1);
    expect(sockets).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(cursorOf(sockets[1])).toBe(11);
    sockets[1].open();
    sockets[1].send(11);
    sockets[1].send(12);
    sockets[1].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(cursorOf(sockets[2])).toBe(12);
    expect(seqs).toEqual([11, 12]);
    expect(resync).toHaveBeenCalledTimes(1);
  });

  it("increases the delay while connections keep failing and resets after opening", async () => {
    const { sockets, resync } = setup(async () => 0);
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(sockets).toHaveLength(2);
    sockets[1].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(1) - 1);
    expect(sockets).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(sockets).toHaveLength(3);
    sockets[2].open();
    sockets[2].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(sockets).toHaveLength(4);
    expect(resync).toHaveBeenCalledTimes(3);
  });

  it("reloads the snapshot when a connection is refused before opening", async () => {
    const cursors = [5, 9];
    const { sockets, resync, cursorOf } = setup(
      async () => cursors.shift() ?? 9,
    );
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(resync).toHaveBeenCalledTimes(2);
    expect(cursorOf(sockets[1])).toBe(9);
  });

  it("retries the resynchronization after a transient failure", async () => {
    const results: (number | Error)[] = [new TypeError("red"), 4];
    const { sockets, resync, statuses } = setup(async () => {
      const result = results.shift();
      if (result instanceof Error) throw result;
      return result ?? 4;
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(sockets).toHaveLength(0);
    expect(statuses).toEqual(["connecting", "reconnecting"]);
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(resync).toHaveBeenCalledTimes(2);
    expect(sockets).toHaveLength(1);
  });

  it("uses a fresh ticket for every connection", async () => {
    const tickets = ["t-1", "t-2"];
    const { sockets, ticket } = setup(
      async () => 0,
      async () => tickets.shift() ?? "t-3",
    );
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].open();
    sockets[0].drop();
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(ticket).toHaveBeenCalledTimes(2);
    expect(
      sockets.map((socket) => new URL(socket.url).searchParams.get("ticket")),
    ).toEqual(["t-1", "t-2"]);
  });

  it("resynchronizes instead of connecting when no ticket is issued", async () => {
    const tickets: (string | Error)[] = [new TypeError("401"), "t-2"];
    const { sockets, resync, statuses } = setup(
      async () => 0,
      async () => {
        const next = tickets.shift();
        if (next instanceof Error) throw next;
        return next ?? "t-3";
      },
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(sockets).toHaveLength(0);
    expect(statuses).toEqual(["connecting", "reconnecting"]);
    await vi.advanceTimersByTimeAsync(reconnectDelay(0));
    expect(resync).toHaveBeenCalledTimes(2);
    expect(sockets).toHaveLength(1);
  });

  it("stops when the run is no longer live", async () => {
    const { sockets, statuses } = setup(async () => null);
    await vi.advanceTimersByTimeAsync(0);
    expect(sockets).toHaveLength(0);
    expect(statuses).toEqual(["connecting", "closed"]);
  });

  it("closes cleanly without further reconnects", async () => {
    const { sockets, statuses, connection } = setup(async () => 0);
    await vi.advanceTimersByTimeAsync(0);
    sockets[0].open();
    connection.close();
    connection.close();
    expect(sockets[0].closed).toBe(true);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(sockets).toHaveLength(1);
    expect(statuses).toEqual(["connecting", "open", "closed"]);
  });

  it("cancels a pending reconnect and an in-flight resynchronization", async () => {
    let finish: (cursor: number) => void = () => undefined;
    const { sockets, connection } = setup(
      () => new Promise((resolve) => (finish = resolve)),
    );
    connection.close();
    finish(3);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(sockets).toHaveLength(0);
  });
});
