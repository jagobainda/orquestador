import type { Event } from "../../api/types";

type EventOf<K extends Event["kind"]> = Extract<Event, { kind: K }>;

export interface ToolItem {
  kind: "tool";
  id: string;
  call: EventOf<"tool_use"> | null;
  result: EventOf<"tool_result"> | null;
}

export type TranscriptItem =
  | { kind: "message"; id: string; event: EventOf<"message"> }
  | ToolItem
  | { kind: "result"; id: string; event: EventOf<"result"> }
  | { kind: "status"; id: string; event: EventOf<"status"> };

const FOLLOW_THRESHOLD_PX = 24;

export function agentTranscript(
  transcript: Event[],
  agentId: string,
): TranscriptItem[] {
  const items: TranscriptItem[] = [];
  const tools = new Map<string, ToolItem>();
  const toolItem = (callId: string, id: string): ToolItem => {
    const existing = tools.get(callId);
    if (existing !== undefined) {
      return existing;
    }
    const created: ToolItem = { kind: "tool", id, call: null, result: null };
    tools.set(callId, created);
    items.push(created);
    return created;
  };
  for (const event of transcript) {
    if (event.agentId !== agentId) {
      continue;
    }
    switch (event.kind) {
      case "tool_use":
        toolItem(event.content.callId, event.id).call = event;
        break;
      case "tool_result":
        toolItem(event.content.callId, event.id).result = event;
        break;
      case "message":
        items.push({ kind: "message", id: event.id, event });
        break;
      case "result":
        items.push({ kind: "result", id: event.id, event });
        break;
      case "status":
        items.push({ kind: "status", id: event.id, event });
        break;
    }
  }
  return items;
}

export function summaryLine(text: string, maxLength = 80): string {
  const [firstLine = "", ...rest] = text.trim().split(/\r?\n/);
  const characters = Array.from(firstLine);
  return rest.length > 0 || characters.length > maxLength
    ? `${characters.slice(0, maxLength).join("").trimEnd()}…`
    : firstLine;
}

export function isNearBottom({
  scrollTop,
  clientHeight,
  scrollHeight,
}: Pick<HTMLElement, "scrollTop" | "clientHeight" | "scrollHeight">): boolean {
  return scrollHeight - scrollTop - clientHeight <= FOLLOW_THRESHOLD_PX;
}
