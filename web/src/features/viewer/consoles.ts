import type { ConsoleOutcome, Event } from "../../api/types";

export type ConsoleState = "running" | ConsoleOutcome;

export const CONSOLE_STATE_LABELS: Record<ConsoleState, string> = {
  running: "En curso",
  succeeded: "Completado",
  failed: "Fallido",
  canceled: "Cancelado",
  unknown: "Desconocido",
};

export interface ConsoleNode {
  id: string;
  agentId: string;
  command: string;
  description: string | null;
  state: ConsoleState;
  startedAt: number;
  durationMs: number | null;
}

interface ConsoleCall {
  node: ConsoleNode;
  background: boolean;
  ended: boolean;
}

const consoleId = (agentId: string, callId: string) => `${agentId} ${callId}`;

function end(
  call: ConsoleCall,
  state: ConsoleOutcome,
  durationMs: number | null,
  timestamp: string,
): void {
  call.ended = true;
  call.node.state = state;
  call.node.durationMs =
    durationMs ?? Math.max(0, Date.parse(timestamp) - call.node.startedAt);
}

export function consoleNodes(
  transcript: Event[],
  isAgentLive: (agentId: string) => boolean,
): Map<string, ConsoleNode[]> {
  const calls = new Map<string, ConsoleCall>();
  for (const event of transcript) {
    if (event.kind === "tool_use" && event.content.console) {
      const { command, description, background } = event.content.console;
      const id = consoleId(event.agentId, event.content.callId);
      calls.set(id, {
        node: {
          id,
          agentId: event.agentId,
          command,
          description,
          state: isAgentLive(event.agentId) ? "running" : "unknown",
          startedAt: Date.parse(event.timestamp),
          durationMs: null,
        },
        background,
        ended: false,
      });
    }
  }
  for (const event of transcript) {
    if (event.kind !== "tool_result" && event.kind !== "console_ended") {
      continue;
    }
    const call = calls.get(consoleId(event.agentId, event.content.callId));
    if (call === undefined || call.ended) {
      continue;
    }
    if (event.kind === "tool_result" && !call.background) {
      const state = event.content.isError ? "failed" : "succeeded";
      end(call, state, null, event.timestamp);
    }
    if (event.kind === "console_ended" && call.background) {
      const { outcome, durationMs } = event.content;
      end(call, outcome, durationMs, event.timestamp);
    }
  }
  const byAgent = new Map<string, ConsoleNode[]>();
  for (const { node } of calls.values()) {
    byAgent.set(node.agentId, [...(byAgent.get(node.agentId) ?? []), node]);
  }
  return byAgent;
}

export function isConsoleLive(node: ConsoleNode): boolean {
  return node.state === "running";
}

export function consoleLabel(node: ConsoleNode): string {
  return node.description ?? node.command;
}

export function consoleDuration(node: ConsoleNode, now: number): number | null {
  if (node.durationMs !== null) {
    return node.durationMs;
  }
  return isConsoleLive(node) ? Math.max(0, now - node.startedAt) : null;
}
