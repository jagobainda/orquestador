import { randomUUID } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";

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

export interface Subagent {
  id: string;
  type: string;
  parent: Subagent | null;
}

export interface ShellCommand {
  id: string;
  command: string;
  description: string | null;
  background: boolean;
}

export type PermissionMode = "bypassPermissions" | "default";

const SESSION = "{session}";
const MODEL = "claude-falso";

export function subagent(
  id: string,
  type: string,
  parent: Subagent | null = null,
): Subagent {
  return { id, type, parent };
}

const agentCall = (agent: Subagent) => `toolu_${agent.id}`;

const spawnDepth = (agent: Subagent): number =>
  agent.parent === null ? 1 : spawnDepth(agent.parent) + 1;

const shellTask = (shell: ShellCommand) => `tarea_${shell.id}`;

function speaker(agent: Subagent | null): Record<string, unknown> {
  return agent === null
    ? { parent_tool_use_id: null }
    : { parent_tool_use_id: agentCall(agent), agent_id: agent.id };
}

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

function system(subtype: string, fields: object): Step {
  return emit({
    type: "system",
    subtype,
    ...fields,
    uuid: randomUUID(),
    session_id: SESSION,
  });
}

function assistantContent(content: object[], agent: Subagent | null): Step {
  return emit({
    type: "assistant",
    uuid: randomUUID(),
    message: { model: MODEL, content },
    session_id: SESSION,
    ...speaker(agent),
  });
}

function toolUse(
  agent: Subagent | null,
  id: string,
  name: string,
  input: object,
): Step {
  return assistantContent([{ type: "tool_use", id, name, input }], agent);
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

function toolResult(
  agent: Subagent | null,
  callId: string,
  content: string,
  extra: object = {},
): Step {
  return emit({
    type: "user",
    uuid: randomUUID(),
    message: {
      role: "user",
      content: [
        { type: "tool_result", tool_use_id: callId, content, ...extra },
      ],
    },
    session_id: SESSION,
    ...speaker(agent),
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

export interface PlanTask {
  id: string;
  phase: string;
  files: string[];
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

  firstTurn(
    reply: string,
    permissionMode: PermissionMode = "bypassPermissions",
  ): Step[] {
    return [
      expectLine(`"type":"user"`),
      emit({
        type: "system",
        subtype: "init",
        session_id: SESSION,
        model: MODEL,
        tools: ["Task", "Bash", "AskUserQuestion"],
        permissionMode,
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

  reply(text: string): Step[] {
    return [
      expectLine(`"type":"user"`),
      state("running"),
      replay(),
      host.say(text),
    ];
  },

  followUp(reply: string): Step[] {
    return [...host.reply(reply), ...host.turnEnd()];
  },

  say(text: string, agent: Subagent | null = null): Step {
    return assistantContent([{ type: "text", text }], agent);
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

  useTool(
    agent: Subagent | null,
    id: string,
    name: string,
    input: object,
  ): Step[] {
    return [toolUse(agent, id, name, input), toolResult(agent, id, "Hecho")];
  },

  launchWorker(command: string[]): Step[] {
    return [
      toolUse(null, "toolu_lanzar", "Bash", {
        command: command.join(" "),
        description: "Lanza un trabajador",
      }),
      `run ${command.join("\t")}`,
    ];
  },

  awaitWorkers(): Step[] {
    return ["wait", toolResult(null, "toolu_lanzar", "Trabajador terminado")];
  },

  startAgent(agent: Subagent, description: string): Step[] {
    return [
      toolUse(agent.parent, agentCall(agent), "Agent", {
        description,
        prompt: description,
        subagent_type: agent.type,
      }),
      system("task_started", {
        task_id: agent.id,
        tool_use_id: agentCall(agent),
        description,
        subagent_type: agent.type,
        is_backgrounded: false,
        spawn_depth: spawnDepth(agent),
        task_type: "local_agent",
      }),
    ];
  },

  finishAgent(agent: Subagent, summary: string): Step[] {
    return [
      system("task_notification", {
        task_id: agent.id,
        tool_use_id: agentCall(agent),
        status: "completed",
        summary,
      }),
      toolResult(agent.parent, agentCall(agent), summary),
    ];
  },

  nativeAgent(taskId: string, description: string, lines: string[]): Step[] {
    const agent = subagent(taskId, "general-purpose");
    return [
      ...host.startAgent(agent, description),
      ...lines.map((text) => host.say(text, agent)),
      ...host.finishAgent(agent, lines.at(-1)!),
    ];
  },

  shell(agent: Subagent | null, shell: ShellCommand): Step[] {
    const use = toolUse(agent, shell.id, "Bash", {
      command: shell.command,
      ...(shell.description === null ? {} : { description: shell.description }),
      ...(shell.background ? { run_in_background: true } : {}),
    });
    if (!shell.background) {
      return [use];
    }
    return [
      use,
      system("task_started", {
        task_id: shellTask(shell),
        tool_use_id: shell.id,
        description: shell.description ?? shell.command,
        is_backgrounded: true,
        task_type: "local_bash",
      }),
      toolResult(
        agent,
        shell.id,
        `Command running in background with ID: ${shellTask(shell)}.`,
      ),
    ];
  },

  shellResult(
    agent: Subagent | null,
    shell: ShellCommand,
    output: string,
    isError = false,
  ): Step {
    return toolResult(agent, shell.id, output, { is_error: isError });
  },

  backgroundEnded(shell: ShellCommand, durationMs: number): Step[] {
    return [
      system("task_updated", {
        task_id: shellTask(shell),
        patch: { status: "completed", end_time: Date.now() },
      }),
      system("task_notification", {
        task_id: shellTask(shell),
        tool_use_id: shell.id,
        status: "completed",
        summary: `Background command "${shell.description ?? shell.command}" completed (exit code 0)`,
        duration_ms: durationMs,
      }),
    ];
  },

  hook(id: string, toolName: string, toolInput: object): Step[] {
    return [
      emit({
        type: "control_request",
        request_id: id,
        request: {
          subtype: "hook_callback",
          callback_id: "orq_pause",
          input: {
            hook_event_name: "PreToolUse",
            tool_name: toolName,
            tool_input: toolInput,
          },
        },
      }),
      expectLine(`"request_id":"${id}"`),
    ];
  },

  plan(tasks: PlanTask[]): Step {
    return `file plan.json ${JSON.stringify({ tasks })}`;
  },

  gate(path: string): Step {
    return `gate ${path}`;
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

export function readHostLaunches(path: string): string[][] {
  if (!existsSync(path)) {
    return [];
  }
  return readFileSync(path, "utf8")
    .split("\n")
    .filter((line) => line !== "")
    .map((line) => line.split("\t"));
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
