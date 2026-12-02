import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

export type Step = string;

export interface AskedQuestion {
  question: string;
  header: string;
  options: { label: string; description: string }[];
  multiSelect: boolean;
}

export interface ToolRequest {
  tool_name: string;
  input: Record<string, unknown>;
  permission_suggestions?: Record<string, unknown>[];
  agent_id?: string;
}

const SESSION = "{session}";
const MODEL = "claude-falso";

function emit(value: object): Step {
  return `emit ${JSON.stringify(value)}`;
}

function expectLine(needle: string): Step {
  return `expect ${needle}`;
}

function state(name: "running" | "requires_action" | "idle"): Step {
  return emit({
    type: "system",
    subtype: "session_state_changed",
    state: name,
    session_id: SESSION,
  });
}

function assistantContent(
  content: object[],
  extra: Record<string, unknown> = { parent_tool_use_id: null },
): Step {
  return emit({
    type: "assistant",
    uuid: randomUUID(),
    message: { model: MODEL, content },
    session_id: SESSION,
    ...extra,
  });
}

function replay(): Step {
  return emit({
    type: "user",
    uuid: "{uuid}",
    isReplay: true,
    message: {
      role: "user",
      content: "<command-name>/orquestador</command-name>",
    },
    parent_tool_use_id: null,
    session_id: SESSION,
  });
}

function toolResult(callId: string, content: string, extra: object = {}): Step {
  return emit({
    type: "user",
    uuid: randomUUID(),
    message: {
      role: "user",
      content: [{ type: "tool_result", tool_use_id: callId, content }],
    },
    parent_tool_use_id: null,
    session_id: SESSION,
    ...extra,
  });
}

function controlRequest(id: string, request: object): Step[] {
  return [
    state("requires_action"),
    emit({ type: "control_request", request_id: id, request }),
    expectLine(`"request_id":"${id}"`),
    "echo",
    state("running"),
  ];
}

export const host = {
  initialize(): Step[] {
    return [
      expectLine(`"subtype":"initialize"`),
      emit({
        type: "control_response",
        response: {
          subtype: "success",
          request_id: "{request_id}",
          response: {
            claude_code_version: "2.1.334",
            commands: [
              { name: "orquestador", description: "Coordina trabajadores" },
            ],
          },
        },
      }),
    ];
  },

  firstTurn(reply: string): Step[] {
    return [
      expectLine(`"type":"user"`),
      emit({
        type: "system",
        subtype: "init",
        session_id: SESSION,
        model: MODEL,
        tools: ["Task", "Bash", "AskUserQuestion"],
        permissionMode: "default",
        claude_code_version: "2.1.334",
      }),
      state("running"),
      replay(),
      emit({
        type: "user",
        uuid: randomUUID(),
        isMeta: true,
        message: {
          role: "user",
          content: [{ type: "text", text: "Contenido sintético de la skill" }],
        },
        parent_tool_use_id: null,
        session_id: SESSION,
      }),
      host.say(reply),
    ];
  },

  followUp(reply: string): Step[] {
    return [
      expectLine(`"type":"user"`),
      state("running"),
      replay(),
      host.say(reply),
      ...host.turnEnd(),
    ];
  },

  say(text: string): Step {
    return assistantContent([{ type: "text", text }]);
  },

  turnEnd(): Step[] {
    return [
      emit({
        type: "result",
        subtype: "success",
        is_error: false,
        result: "Turno terminado",
        uuid: randomUUID(),
        session_id: SESSION,
      }),
      state("idle"),
    ];
  },

  ask(id: string, questions: AskedQuestion[]): Step[] {
    return controlRequest(id, {
      subtype: "can_use_tool",
      tool_name: "AskUserQuestion",
      display_name: "AskUserQuestion",
      input: { questions },
      tool_use_id: `toolu_${id}`,
      requires_user_interaction: true,
    });
  },

  permission(id: string, request: ToolRequest): Step[] {
    return controlRequest(id, {
      subtype: "can_use_tool",
      display_name: request.tool_name,
      tool_use_id: `toolu_${id}`,
      ...request,
    });
  },

  launchWorker(command: string[]): Step[] {
    return [
      assistantContent([
        {
          type: "tool_use",
          id: "toolu_lanzar",
          name: "Bash",
          input: {
            command: command.join(" "),
            description: "Lanza un trabajador",
          },
        },
      ]),
      `run ${command.join("\t")}`,
    ];
  },

  awaitWorkers(): Step[] {
    return ["wait", toolResult("toolu_lanzar", "Trabajador terminado")];
  },

  nativeAgent(taskId: string, description: string, lines: string[]): Step[] {
    const callId = `toolu_${taskId}`;
    const child = { parent_tool_use_id: callId, agent_id: taskId };
    return [
      assistantContent([
        {
          type: "tool_use",
          id: callId,
          name: "Agent",
          input: {
            description,
            prompt: description,
            subagent_type: "general-purpose",
          },
        },
      ]),
      emit({
        type: "system",
        subtype: "task_started",
        task_id: taskId,
        tool_use_id: callId,
        description,
        task_type: "local_agent",
        uuid: randomUUID(),
        session_id: SESSION,
      }),
      ...lines.map((text) => assistantContent([{ type: "text", text }], child)),
      emit({
        type: "system",
        subtype: "task_notification",
        task_id: taskId,
        tool_use_id: callId,
        status: "completed",
        summary: lines.at(-1),
        uuid: randomUUID(),
        session_id: SESSION,
      }),
    ];
  },

  stayOpen(): Step[] {
    return ["eof"];
  },
};

export function writeScript(path: string, steps: Step[]): void {
  writeFileSync(path, steps.join("\n"));
}

export interface HostLine {
  type: string;
  message?: { content: string };
  response?: {
    subtype: string;
    request_id: string;
    response: Record<string, unknown>;
  };
}

export function readHostLog(path: string): HostLine[] {
  return readFileSync(path, "utf8")
    .split("\n")
    .filter((line) => line !== "")
    .map((line) => JSON.parse(line) as HostLine);
}

export function controlReply(
  lines: HostLine[],
  requestId: string,
): Record<string, unknown> | undefined {
  return lines.find(
    (line) =>
      line.type === "control_response" &&
      line.response?.request_id === requestId,
  )?.response?.response;
}
