import { describe, expect, it } from "vitest";

import type { Event, EventBody } from "../../api/types";
import { agentTranscript, isNearBottom, summaryLine } from "./transcript";

const event = (id: string, agentId: string, body: EventBody): Event => ({
  id,
  runId: "11111111-1111-4111-8111-111111111111",
  agentId,
  parentAgentId: agentId === "root" ? null : "root",
  role: null,
  provider: "example",
  model: null,
  effort: null,
  timestamp: "2026-12-02T18:00:00Z",
  receivedAt: "2026-12-02T18:00:00Z",
  timestampSource: "provider",
  ...body,
});

const message = (id: string, agentId: string, text: string) =>
  event(id, agentId, {
    kind: "message",
    content: { speaker: "assistant", text, provisional: false },
  });

const toolUse = (id: string, callId: string) =>
  event(id, "task:a", {
    kind: "tool_use",
    content: { callId, name: "Read", inputSummary: "README.md" },
  });

const toolResult = (id: string, callId: string, isError = false) =>
  event(id, "task:a", {
    kind: "tool_result",
    content: { callId, output: "Hecho", isError },
  });

describe("agentTranscript", () => {
  it("keeps only the selected agent in transcript order", () => {
    const items = agentTranscript(
      [
        message("m1", "root", "Orquestador"),
        message("m2", "task:a", "Reviso"),
        event("s1", "task:a", {
          kind: "status",
          content: { state: "completed", detail: null },
        }),
        event("r1", "task:a", {
          kind: "result",
          content: {
            scope: "worker",
            outcome: "failed",
            summary: null,
            exitCode: 1,
          },
        }),
      ],
      "task:a",
    );
    expect(items.map((item) => [item.kind, item.id])).toEqual([
      ["message", "m2"],
      ["status", "s1"],
      ["result", "r1"],
    ]);
  });

  it("joins tool results to their call at the call position", () => {
    const items = agentTranscript(
      [
        toolUse("u1", "call_1"),
        toolUse("u2", "call_2"),
        message("m1", "task:a", "Sigo"),
        toolResult("t2", "call_2", true),
        toolResult("t1", "call_1"),
      ],
      "task:a",
    );
    expect(items).toHaveLength(3);
    expect(items[0]).toMatchObject({
      kind: "tool",
      id: "u1",
      call: { id: "u1" },
      result: { id: "t1" },
    });
    expect(items[1]).toMatchObject({
      kind: "tool",
      id: "u2",
      result: { content: { isError: true } },
    });
    expect(items[2]).toMatchObject({ kind: "message", id: "m1" });
  });

  it("keeps pending calls and early results", () => {
    const items = agentTranscript(
      [toolResult("t1", "call_1"), toolUse("u2", "call_2")],
      "task:a",
    );
    expect(items[0]).toMatchObject({ id: "t1", call: null });
    expect(items[1]).toMatchObject({ id: "u2", result: null });
    expect(
      agentTranscript(
        [toolResult("t1", "call_1"), toolUse("u1", "call_1")],
        "task:a",
      ),
    ).toMatchObject([{ id: "t1", call: { id: "u1" }, result: { id: "t1" } }]);
  });
});

describe("summaryLine", () => {
  it("keeps short single lines intact", () => {
    expect(summaryLine("  README.md  ")).toBe("README.md");
  });

  it("marks dropped lines and long text with an ellipsis", () => {
    expect(summaryLine('{"command":"ls"}\r\n{"cwd":"C:\\\\"}')).toBe(
      '{"command":"ls"}…',
    );
    expect(summaryLine("abcdef", 3)).toBe("abc…");
    expect(summaryLine("😀😀😀", 3)).toBe("😀😀😀");
    expect(summaryLine("😀😀😀😀", 3)).toBe("😀😀😀…");
  });
});

describe("isNearBottom", () => {
  it("follows the end only within the threshold", () => {
    expect(
      isNearBottom({ scrollTop: 600, clientHeight: 400, scrollHeight: 1000 }),
    ).toBe(true);
    expect(
      isNearBottom({ scrollTop: 580, clientHeight: 400, scrollHeight: 1000 }),
    ).toBe(true);
    expect(
      isNearBottom({ scrollTop: 500, clientHeight: 400, scrollHeight: 1000 }),
    ).toBe(false);
  });
});
