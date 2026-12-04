import { describe, expect, it } from "vitest";

import type { ConsoleCall, Event, EventBody } from "../../api/types";
import {
  consoleDuration,
  consoleLabel,
  consoleNodes,
  isConsoleLive,
} from "./consoles";

const START = "2026-12-02T18:00:00Z";

const event = (
  id: string,
  agentId: string,
  timestamp: string,
  body: EventBody,
): Event => ({
  id,
  runId: "r",
  agentId,
  parentAgentId: null,
  role: null,
  provider: "claude",
  model: null,
  effort: null,
  timestamp,
  receivedAt: timestamp,
  timestampSource: "provider",
  ...body,
});

const call = (
  agentId: string,
  callId: string,
  console: ConsoleCall | null,
): Event =>
  event(`use-${agentId}-${callId}`, agentId, START, {
    kind: "tool_use",
    content: { callId, name: "Bash", inputSummary: "", console },
  });

const result = (
  agentId: string,
  callId: string,
  timestamp: string,
  isError = false,
): Event =>
  event(`result-${agentId}-${callId}`, agentId, timestamp, {
    kind: "tool_result",
    content: { callId, output: "", isError },
  });

const ended = (
  agentId: string,
  callId: string,
  outcome: "succeeded" | "failed" | "canceled" | "unknown",
  durationMs: number | null,
): Event =>
  event(`ended-${agentId}-${callId}`, agentId, "2026-12-02T18:01:00Z", {
    kind: "console_ended",
    content: { callId, outcome, exitCode: null, durationMs },
  });

const foreground = (command: string, description: string | null = null) => ({
  command,
  description,
  background: false,
});

const background = (command: string) => ({
  command,
  description: null,
  background: true,
});

describe("consoleNodes", () => {
  it("closes foreground commands with their tool result", () => {
    const nodes = consoleNodes(
      [
        call("root", "c1", foreground("npm test", "Pruebas")),
        call("root", "c2", foreground("npm run lint")),
        result("root", "c1", "2026-12-02T18:00:05Z"),
        result("root", "c2", "2026-12-02T18:00:02Z", true),
      ],
      () => true,
    ).get("root");
    expect(nodes?.map((node) => [node.state, node.durationMs])).toEqual([
      ["succeeded", 5000],
      ["failed", 2000],
    ]);
    expect(nodes?.map(consoleLabel)).toEqual(["Pruebas", "npm run lint"]);
    expect(nodes?.map(isConsoleLive)).toEqual([false, false]);
  });

  it("keeps background commands open until console_ended", () => {
    const transcript = [
      call("task:a", "c1", background("npm run dev")),
      result("task:a", "c1", "2026-12-02T18:00:01Z"),
    ];
    const [running] = consoleNodes(transcript, () => true).get("task:a") ?? [];
    expect(running.state).toBe("running");
    expect(consoleDuration(running, Date.parse("2026-12-02T18:00:30Z"))).toBe(
      30_000,
    );
    const [finished] =
      consoleNodes(
        [
          ...transcript,
          ended("task:a", "c1", "canceled", 42_000),
          ended("task:a", "c1", "succeeded", 1),
        ],
        () => true,
      ).get("task:a") ?? [];
    expect([finished.state, finished.durationMs]).toEqual(["canceled", 42_000]);
    const [timed] =
      consoleNodes(
        [...transcript, ended("task:a", "c1", "failed", null)],
        () => true,
      ).get("task:a") ?? [];
    expect(timed.durationMs).toBe(60_000);
  });

  it("marks commands without an end as unknown once their agent is over", () => {
    const nodes = consoleNodes(
      [
        call("root", "c1", background("sleep 99")),
        call("task:a", "c2", background("sleep 99")),
      ],
      (agentId) => agentId === "root",
    );
    const [live] = nodes.get("root") ?? [];
    const [node] = nodes.get("task:a") ?? [];
    expect(live.state).toBe("running");
    expect(node.state).toBe("unknown");
    expect([isConsoleLive(live), isConsoleLive(node)]).toEqual([true, false]);
    expect(consoleDuration(node, Date.now())).toBeNull();
  });

  it("matches calls by agent and ignores tools without console data", () => {
    const nodes = consoleNodes(
      [
        call("root", "c1", foreground("ls")),
        call("root", "c2", null),
        result("task:b", "c1", "2026-12-02T18:00:05Z"),
      ],
      () => true,
    );
    expect(nodes.get("root")?.map((node) => [node.id, node.state])).toEqual([
      ["root c1", "running"],
    ]);
    expect(nodes.has("task:b")).toBe(false);
  });
});
