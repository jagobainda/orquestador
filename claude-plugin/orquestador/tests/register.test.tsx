import { expect, test } from "claude-code/testing";
import type { Engine } from "claude-code/testing";
import type {
  AgentInfo,
  Chunk,
  On,
  ProcessSpawnChunk,
  ProcessSpawnRequest,
} from "claude-code";

type FakeOrq = {
  pieces?: ProcessSpawnChunk[];
  code?: number;
  cannotStart?: true;
};

type World = {
  type: string;
  prompt: string;
  orq?: FakeOrq;
  report?: string;
};

const AGENT_ID = "a1";

const HEADER = {
  modelo: "gpt-5.5",
  rol: "implementacion",
  esfuerzo: "high",
  repo: "C:\\Repos\\mi repo",
  meta: "C:\\Temp\\run 1\\meta.json",
  salida: "C:\\Temp\\run 1\\informe.md",
  briefs: ["C:\\Temp\\briefs\\comun.md"],
};

const agent = (type: string): AgentInfo => ({
  id: AGENT_ID,
  description: "[P1] pista",
  type,
  status: "running",
  kind: "local_agent",
  taskStatus: "running",
  label: "[P1] pista",
  startTime: 0,
  cwd: "C:\\Repos\\mi repo",
  tokenCount: 0,
  tokenSamples: [],
  hasRow: true,
});

function fakeEngine(on: On, world: World) {
  const spawned: ProcessSpawnRequest[] = [];
  const ran: { argv: readonly string[]; cwd?: string }[] = [];
  const closed: string[] = [];
  const reads: string[] = [];
  const times = [1_000, 13_400];
  on("agent.list", () => ({ value: [agent(world.type)] }));
  on("session.messages", () => ({
    value: [
      { role: "user", text: "mensaje anterior", toolUses: [] },
      { role: "assistant", text: "respuesta", toolUses: [] },
      { role: "user", text: world.prompt, toolUses: [] },
    ],
  }));
  on("clock.now", () => ({ value: times.shift() ?? 13_400 }));
  on("fs.read", (_, e) => {
    reads.push(e.path);
    return e.path === HEADER.salida && world.report !== undefined
      ? { value: world.report }
      : { deny: "no existe" };
  });
  on("process.run", (_, e) => {
    ran.push({ argv: e.argv, cwd: e.init?.cwd });
    return {
      value: {
        exitCode: 0,
        stdout: '{"solicitado":true}',
        stderr: "",
        isStdoutTruncated: false,
        isStderrTruncated: false,
      },
    };
  });
  on("process.spawn", async function* (_, e) {
    spawned.push({ argv: e.argv, cwd: e.cwd, input: e.input });
    if (world.orq?.cannotStart) return { deny: "no se encuentra el programa" };
    try {
      for (const piece of world.orq?.pieces ?? []) yield piece;
    } finally {
      closed.push(e.argv[1] ?? "");
    }
    return { value: { code: world.orq?.code ?? 0, signal: null } };
  });
  on("turn.step", async function* (_, e) {
    yield { kind: "text", index: 0, text: "modelo" };
    return {
      turnId: e.turnId,
      index: e.index,
      answer: "modelo",
      toolUses: [],
      stopReason: "end_turn",
      usage: null,
    };
  });
  return { spawned, ran, closed, reads };
}

async function step($: Engine, agentId?: string) {
  const stream = $.turn.step({
    turnId: "t1",
    index: 0,
    model: "haiku",
    messageCount: 3,
    agentId,
  });
  const chunks: Chunk<"turn.step">[] = [];
  for (;;) {
    const item = await stream.next();
    if (item.done) {
      return { chunks, result: item.value };
    }
    chunks.push(item.value);
  }
}

const texts = (chunks: Chunk<"turn.step">[], kind: "text" | "thinking") =>
  chunks.flatMap((chunk) => (chunk.kind === kind ? [chunk.text] : []));

const FINISHED: FakeOrq = {
  pieces: [
    { stream: "stderr", text: "codex: leyendo el repo\n" },
    { stream: "stderr", text: "codex: Edit src/a.ts\n" },
    { stream: "stdout", text: '{"estado":"terminado",' },
    { stream: "stdout", text: '"codigo_salida":0,"timeout_s":1800}\n' },
  ],
};

test("a codex worker runs orq lanzar with the brief on stdin and answers with its report", async ($, on) => {
  const { spawned } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: `${JSON.stringify(HEADER)}\n## Pista P1\nhaz algo`,
    orq: FINISHED,
    report: "# Informe P1\n\nhecho\n",
  });

  const { chunks, result } = await step($, AGENT_ID);

  expect(spawned).toEqual([
    {
      argv: [
        "orq",
        "lanzar",
        "--sin-sandbox-autorizado",
        "--orquestador=claude",
        "--proveedor=codex",
        "--modelo=gpt-5.5",
        "--rol=implementacion",
        "--repo=C:\\Repos\\mi repo",
        "--meta=C:\\Temp\\run 1\\meta.json",
        "--salida=C:\\Temp\\run 1\\informe.md",
        "--brief=C:\\Temp\\briefs\\comun.md",
        "--brief=-",
        "--progreso",
      ],
      cwd: "C:\\Repos\\mi repo",
      input: "## Pista P1\nhaz algo",
    },
  ]);
  expect(texts(chunks, "thinking").slice(1)).toEqual([
    "codex: leyendo el repo\n",
    "codex: Edit src/a.ts\n",
  ]);
  const answer =
    "# Informe P1\n\nhecho\n\norq lanzar: terminado (código 0, 12 s de 1800 s, meta C:\\Temp\\run 1\\meta.json)";
  expect(texts(chunks, "text")).toEqual([answer]);
  expect(chunks.some((chunk) => chunk.kind === "tool")).toBe(false);
  expect(chunks.at(-1)).toEqual({
    kind: "stop",
    stopReason: "end_turn",
    usage: null,
  });
  expect(result).toEqual({
    turnId: "t1",
    index: 0,
    answer,
    toolUses: [],
    stopReason: "end_turn",
    usage: null,
  });
});

test(
  "orqPath from the options is the executable",
  { options: { orqPath: "C:\\Program Files\\Orq\\orq.exe" } },
  async ($, on) => {
    const { spawned } = fakeEngine(on, {
      type: "orquestador:kimi",
      prompt: JSON.stringify(HEADER),
      orq: FINISHED,
    });

    await step($, AGENT_ID);

    expect(spawned[0]?.argv.slice(0, 2)).toEqual([
      "C:\\Program Files\\Orq\\orq.exe",
      "lanzar",
    ]);
    expect(spawned[0]?.argv).toContain("--proveedor=kimi");
    expect(spawned[0]?.argv).not.toContain("--brief=-");
    expect(spawned[0]?.input).toBe("");
  },
);

test("a failed worker with a meta can return its partial report", async ($, on) => {
  fakeEngine(on, {
    type: "orquestador:antigravity",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        { stream: "stderr", text: "aviso: trabajador interrumpido\n" },
        { stream: "stdout", text: '{"estado":"fallido","timeout_s":null}' },
      ],
      code: 1,
    },
    report: "Informe parcial.",
  });

  const { result } = await step($, AGENT_ID);

  expect(result.answer).toBe(
    "Informe parcial.\n\norq lanzar: fallido (código 1, 12 s, meta C:\\Temp\\run 1\\meta.json)",
  );
});

for (const { name, meta } of [
  {
    name: "without timeout_s",
    meta: '{"estado":"terminado","codigo_salida":0}',
  },
  {
    name: "with a text timeout_s",
    meta: '{"estado":"terminado","timeout_s":"1800"}',
  },
]) {
  test(`a valid meta ${name} keeps the fallback status line`, async ($, on) => {
    fakeEngine(on, {
      type: "orquestador:codex",
      prompt: JSON.stringify(HEADER),
      orq: { pieces: [{ stream: "stdout", text: meta }] },
      report: "Informe.",
    });

    const { result } = await step($, AGENT_ID);

    expect(result.answer).toBe(
      "Informe.\n\norq lanzar: terminado (código 0, 12 s, meta C:\\Temp\\run 1\\meta.json)",
    );
  });
}

test("exit code 2 returns diagnostics without reading an existing report", async ($, on) => {
  const { reads } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        {
          stream: "stderr",
          text: "error: unexpected argument '--progreso' found\n",
        },
      ],
      code: 2,
    },
    report: "Informe anterior.",
  });

  const { result } = await step($, AGENT_ID);

  expect(reads).toEqual([]);
  expect(result.answer).toBe(
    "error: unexpected argument '--progreso' found\n\norq lanzar: sin estado (código 2, 12 s, meta C:\\Temp\\run 1\\meta.json)",
  );
});

test("a failure without meta streams progress and keeps only the last twenty diagnostics", async ($, on) => {
  const earlier = Array.from({ length: 20 }, (_, line) => `aviso: ${line}`);
  const { reads } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        {
          stream: "stderr",
          text: earlier.join("\n") + "\nasistente: secreto-",
        },
        { stream: "stderr", text: "ficticio\r\nherramienta: leer\nav" },
        { stream: "stderr", text: "iso: informe incompleto\nerror: fallo" },
      ],
      code: 1,
    },
    report: "Informe anterior.",
  });

  const { chunks, result } = await step($, AGENT_ID);

  expect(texts(chunks, "thinking").slice(1)).toEqual([
    ...earlier.map((line) => line + "\n"),
    "asistente: secreto-ficticio\r\n",
    "herramienta: leer\n",
    "aviso: informe incompleto\n",
    "error: fallo",
  ]);
  expect(reads).toEqual([]);
  expect(result.answer).toBe(
    [
      ...earlier.slice(2),
      "aviso: informe incompleto",
      "error: fallo",
      "",
      "orq lanzar: sin estado (código 1, 12 s, meta C:\\Temp\\run 1\\meta.json)",
    ].join("\n"),
  );
});

test("orq that cannot start answers with the reason without reading a report", async ($, on) => {
  const { reads } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: { cannotStart: true },
    report: "Informe anterior.",
  });

  const { result } = await step($, AGENT_ID);

  expect(reads).toEqual([]);
  expect(result.answer).toEndWith(
    "no se encuentra el programa (código -, 12 s, meta C:\\Temp\\run 1\\meta.json)",
  );
  expect(result.answer).toStartWith("orq lanzar: no arrancó: ");
});

test("an invalid header answers the error and launches nothing", async ($, on) => {
  const { spawned } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: '{"modelo":"x"',
  });

  const { chunks, result } = await step($, AGENT_ID);

  expect(spawned).toEqual([]);
  expect(result.answer).toStartWith("orquestador: ");
  expect(result.usage).toBeNull();
  expect(chunks.map((chunk) => chunk.kind)).toEqual(["text", "stop"]);
});

test("the main conversation and other agent types go to the model", async ($, on) => {
  const { spawned } = fakeEngine(on, {
    type: "general-purpose",
    prompt: JSON.stringify(HEADER),
    orq: FINISHED,
  });

  expect((await step($)).result.answer).toBe("modelo");
  expect((await step($, AGENT_ID)).result.answer).toBe("modelo");
  expect(spawned).toEqual([]);
});

test("the agent row shows provider, model and effort once launched", async ($, on) => {
  fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: FINISHED,
  });
  on("ui.render", { component: "AgentRow" }, ($, e) => {
    const { Text } = $.ui.resolve(e);
    return <Text>{e.props.label}</Text>;
  });
  const row = {
    ...agent("orquestador:codex"),
    rowIds: [AGENT_ID],
    isHidden: false,
  };

  for (const surface of ["terminal", "desktop", "vscode"] as const) {
    const before = await $.ui.mount({
      plugin: "orquestador",
      surface,
      component: "AgentRow",
      props: row,
    });
    expect((await before.find({ type: "Text" }))?.text).toBe("[P1] pista");
    await before.unmount();
  }

  await step($, AGENT_ID);

  for (const surface of ["terminal", "desktop", "vscode"] as const) {
    const after = await $.ui.mount({
      plugin: "orquestador",
      surface,
      component: "AgentRow",
      props: row,
    });
    expect((await after.find({ type: "Text" }))?.text).toBe(
      "codex · gpt-5.5 · high",
    );
    await after.unmount();
  }
});

test("a step closed while orq runs calls orq cancelar and closes the child", async ($, on) => {
  const { ran, closed } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: { pieces: [{ stream: "stderr", text: "codex: trabajando\n" }] },
  });
  const stream = $.turn.step({
    turnId: "t1",
    index: 0,
    model: "haiku",
    messageCount: 3,
    agentId: AGENT_ID,
  });

  for (;;) {
    const item = await stream.next();
    if (
      item.done ||
      (item.value.kind === "thinking" && item.value.text.startsWith("codex:"))
    )
      break;
  }
  await stream.return(undefined as never);

  expect(ran).toEqual([
    {
      argv: ["orq", "cancelar", "--meta=C:\\Temp\\run 1\\meta.json"],
      cwd: "C:\\Repos\\mi repo",
    },
  ]);
  expect(closed).toEqual(["lanzar"]);
});
