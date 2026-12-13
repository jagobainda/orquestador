import { atom, read, update } from "claude-code";
import type {
  Chunk,
  EngineInterface,
  ProcessSpawnResult,
  Register,
  TurnStepResult,
} from "claude-code";
import {
  cancelArgv,
  finalText,
  launchArgv,
  parsePrompt,
  readEquivalent,
  readMeta,
  rowLabel,
} from "./launch";
import type { Launch } from "./launch";

const AGENT_TYPE_PREFIX = "orquestador:";
const DIAGNOSTIC_LINES = 20;
const REPORT_STATES = {
  completed: "terminado",
  failed: "fallido",
  stopped: "cancelado",
} as const;

const labels = atom(
  { plugin: "orquestador", key: "labels" } as const,
  {},
  { shape: "labels-1" },
);

const thinking = (text: string): Chunk<"turn.step"> => ({
  kind: "thinking",
  index: 0,
  text,
});

async function findAgent($: EngineInterface, agentId: string) {
  return (await $.agent.list()).find((agent) => agent.id === agentId);
}

const workerProvider = (type?: string) =>
  type?.startsWith(AGENT_TYPE_PREFIX)
    ? type.slice(AGENT_TYPE_PREFIX.length)
    : undefined;

async function closeNativeAssignment(
  $: EngineInterface,
  orq: string,
  agentId: string,
  status: keyof typeof REPORT_STATES,
) {
  const agent = await findAgent($, agentId);
  if (agent === undefined) return;
  const taskId = /^\[([^\p{White_Space}\]]{1,80})\] /u.exec(
    agent.description,
  )?.[1];
  if (taskId === undefined) return;

  const data = {
    tarea_id: taskId,
    proveedor: "claude",
    estado: REPORT_STATES[status],
    duracion_s:
      Math.round(Math.max(0, (await $.clock.now()) - agent.startTime) / 100) /
      10,
  };
  await $.process.run(
    [orq, "registrar", "cierre", `--datos=${JSON.stringify(data)}`],
    { cwd: agent.cwd },
  );
}

async function lastPrompt($: EngineInterface, agentId: string) {
  const messages = await $.session.messages({ agentId });
  if (!Array.isArray(messages)) return "";
  return (
    messages.filter((message) => message.role === "user").at(-1)?.text ?? ""
  );
}

async function* answerWith(
  step: { turnId: string; index: number },
  answer: string,
  index: number,
) {
  yield { kind: "text", index, text: answer } satisfies Chunk<"turn.step">;
  yield {
    kind: "stop",
    stopReason: "end_turn",
    usage: null,
  } satisfies Chunk<"turn.step">;
  const result: TurnStepResult = {
    turnId: step.turnId,
    index: step.index,
    answer,
    toolUses: [],
    stopReason: "end_turn",
    usage: null,
  };
  return result;
}

const errorText = (error: unknown) =>
  error instanceof Error ? error.message : String(error);

async function* runWorker(
  $: EngineInterface,
  signal: AbortSignal,
  orq: string,
  provider: string,
  launch: Launch,
) {
  const { header } = launch;
  const argv = launchArgv(orq, provider, launch);
  yield thinking(`${argv.join(" ")}\n`);

  const started = await $.clock.now();
  let stdout = "";
  let pending = "";
  const diagnostics: string[] = [];
  function rememberDiagnostic(line: string) {
    if (line.startsWith("error: ") || line.startsWith("aviso: ")) {
      if (diagnostics.length === DIAGNOSTIC_LINES) diagnostics.shift();
      diagnostics.push(line.replace(/\r$/, ""));
    }
  }
  let ended: ProcessSpawnResult | undefined;
  let failure: string | undefined;
  try {
    const child = $.process.spawn({
      argv,
      cwd: header.repo,
      input: launch.stdinBrief ?? "",
    });
    for await (const piece of child) {
      if (piece.stream === "stdout") {
        stdout += piece.text;
      } else {
        const lines = (pending + piece.text).split("\n");
        pending = lines.pop() ?? "";
        for (const line of lines) {
          rememberDiagnostic(line);
          yield thinking(line + "\n");
        }
      }
    }
    ended = await child.result;
  } catch (error) {
    if (!signal.aborted) failure = errorText(error);
  } finally {
    if (signal.aborted || (ended === undefined && failure === undefined)) {
      await $.process
        .run(cancelArgv(orq, header), { cwd: header.repo })
        .catch(() => undefined);
    }
  }

  if (signal.aborted) return `orq lanzar: cancelado (meta ${header.meta})`;

  if (pending !== "") {
    rememberDiagnostic(pending);
    yield thinking(pending);
  }

  const seconds = Math.round(((await $.clock.now()) - started) / 1000);
  const code = ended?.code ?? null;
  const meta = failure === undefined && code !== 2 ? readMeta(stdout) : {};
  const report =
    meta.state === undefined
      ? ""
      : await $.fs.read(header.salida).catch(() => "");
  return finalText({
    ...meta,
    report: typeof report === "string" ? report : "",
    diagnostics,
    code,
    failure,
    seconds,
    meta: header.meta,
  });
}

export const register: Register = (on, options) => {
  const orq =
    typeof options.orqPath === "string" && options.orqPath.trim() !== ""
      ? options.orqPath
      : "orq";

  on("agent.spawn", async ($, e, next) => {
    const provider = workerProvider(e.subagentType);
    if (provider === undefined) return next(e);

    const launch = parsePrompt(e.prompt);
    if ("error" in launch) return next(e);

    const result = await $.process
      .run([
        orq,
        "modelo",
        "equivalente",
        `--proveedor=${provider}`,
        `--modelo=${launch.header.modelo}`,
      ])
      .catch(() => undefined);
    const model =
      result?.exitCode === 0 ? readEquivalent(result.stdout) : undefined;
    return next(model === undefined ? e : { ...e, model });
  }).catch((_, e, next) => next(e));

  on("agent.report", async ($, e, next) => {
    if (
      e.parentAgentId === undefined &&
      !e.subagentType.startsWith(AGENT_TYPE_PREFIX)
    ) {
      await closeNativeAssignment($, orq, e.agentId, e.status).catch(
        () => undefined,
      );
    }
    return await next(e);
  }).catch(async (_, e, next) => await next(e));

  on("turn.step", async function* ($, e, next) {
    const agentId = e.agentId;
    const provider =
      agentId === undefined
        ? undefined
        : workerProvider((await findAgent($, agentId))?.type);
    if (agentId === undefined || provider === undefined) return yield* next(e);

    const launch = parsePrompt(await lastPrompt($, agentId));
    if ("error" in launch) return yield* answerWith(e, launch.error, 0);

    await update($, labels, (all) => ({
      ...all,
      [agentId]: rowLabel(provider, launch.header),
    }));
    const answer = yield* runWorker($, next.signal, orq, provider, launch);
    return yield* answerWith(e, answer, 1);
  });

  on("ui.render", { component: "AgentRow" }, async ($, e, next) => {
    const label = (await read($, labels))[e.props.id];
    return next(
      label === undefined ? e : { ...e, props: { ...e.props, label } },
    );
  });
};
