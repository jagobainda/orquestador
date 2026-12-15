import { expect, test } from "claude-code/testing";
import type { Engine } from "claude-code/testing";
import type {
  AgentInfo,
  AgentReportInput,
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
  description?: string;
  startTime?: number;
  times?: number[];
  orq?: FakeOrq;
  run?: { stdout?: string; code?: number; cannotStart?: true };
  report?: string;
  metaFile?: string;
};

const AGENT_ID = "a1";
const CORE = { plugin: "engine", tier: "core" } as const;

const HEADER = {
  modelo: "gpt-5.5",
  rol: "implementacion",
  esfuerzo: "high",
  repo: "C:\\Repos\\mi repo",
  meta: "C:\\Temp\\run 1\\meta.json",
  salida: "C:\\Temp\\run 1\\informe.md",
  briefs: ["C:\\Temp\\briefs\\comun.md"],
};

const agent = (
  type: string,
  description = "[P1] pista",
  startTime = 250,
): AgentInfo => ({
  id: AGENT_ID,
  description,
  type,
  status: "running",
  kind: "local_agent",
  taskStatus: "running",
  label: "[P1] pista",
  startTime,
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
  const times = [...(world.times ?? [1_000, 13_400])];
  const lastTime = times.at(-1) ?? 13_400;
  on("agent.list", () => ({
    value: [agent(world.type, world.description, world.startTime)],
  }));
  on("agent.spawn", (_, e) => ({
    agentId: AGENT_ID,
    model: e.model ?? "haiku",
  }));
  on("agent.report", (_, e) => ({ text: e.text, review: "none" }));
  on("session.messages", () => ({
    value: [
      { role: "user", text: "mensaje anterior", toolUses: [] },
      { role: "assistant", text: "respuesta", toolUses: [] },
      { role: "user", text: world.prompt, toolUses: [] },
    ],
  }));
  on("clock.now", () => ({ value: times.shift() ?? lastTime }));
  on("fs.read", (_, e) => {
    reads.push(e.path);
    if (e.path === HEADER.salida && world.report !== undefined)
      return { value: world.report };
    if (e.path === HEADER.meta && world.metaFile !== undefined)
      return { value: world.metaFile };
    return { deny: "no existe" };
  });
  on("process.run", (_, e) => {
    ran.push({ argv: e.argv, cwd: e.init?.cwd });
    if (world.run?.cannotStart) return { deny: "no se encuentra el programa" };
    return {
      value: {
        exitCode: world.run?.code ?? 0,
        stdout: world.run?.stdout ?? '{"solicitado":true}',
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

const spawnAgent = ($: Engine, { type, prompt }: World, model = "haiku") =>
  $.agent.spawn({
    tool_use_id: "agent-call",
    prompt,
    description: "[P1] pista",
    subagentType: type,
    provider: CORE,
    model,
    parentModel: "opus",
    background: false,
    fork: false,
  });

const reportAgent = (
  $: Engine,
  subagentType: string,
  status: AgentReportInput["status"],
  parentAgentId?: string,
) =>
  $.agent.report({
    agentId: AGENT_ID,
    parentAgentId,
    subagentType,
    provider: CORE,
    status,
    text: "# Informe nativo\n\nResultado.",
  });

for (const model of ["fable", "opus", "sonnet", "haiku"]) {
  test(
    `a worker spawns with the ${model} equivalent returned by orq`,
    { options: { orqPath: "C:\\Program Files\\Orq\\orq.exe" } },
    async ($, on) => {
      const world = {
        type: "orquestador:codex",
        prompt: `${JSON.stringify({ ...HEADER, modelo: "--modelo-raro" })}\n## Pista`,
        run: { stdout: JSON.stringify({ equivalente_claude: model }) },
      };
      const { ran } = fakeEngine(on, world);

      expect(await spawnAgent($, world)).toEqual({ agentId: AGENT_ID, model });
      expect(ran.map(({ argv }) => argv)).toEqual([
        [
          "C:\\Program Files\\Orq\\orq.exe",
          "modelo",
          "equivalente",
          "--proveedor=codex",
          "--modelo=--modelo-raro",
        ],
      ]);
    },
  );
}

for (const { name, run } of [
  { name: "a null equivalent", run: { stdout: '{"equivalente_claude":null}' } },
  {
    name: "an unknown equivalent",
    run: { stdout: '{"equivalente_claude":"inherit"}' },
  },
  { name: "broken JSON", run: { stdout: '{"equivalente_claude":' } },
  {
    name: "a nonzero exit",
    run: { code: 2, stdout: '{"equivalente_claude":"opus"}' },
  },
  { name: "a start failure", run: { cannotStart: true } as const },
]) {
  test(`a worker keeps its model after ${name}`, async ($, on) => {
    const world = {
      type: "orquestador:kimi",
      prompt: JSON.stringify(HEADER),
      run,
    };
    const { ran } = fakeEngine(on, world);

    expect(await spawnAgent($, world, "sonnet")).toEqual({
      agentId: AGENT_ID,
      model: "sonnet",
    });
    expect(ran).toHaveLength(1);
  });
}

for (const { name, type, prompt } of [
  {
    name: "an invalid header",
    type: "orquestador:antigravity",
    prompt: '{"modelo":"x"}',
  },
  { name: "a native type", type: "Explore", prompt: JSON.stringify(HEADER) },
]) {
  test(`a spawn with ${name} skips the model lookup`, async ($, on) => {
    const world = { type, prompt };
    const { ran } = fakeEngine(on, world);

    expect(await spawnAgent($, world, "sonnet")).toEqual({
      agentId: AGENT_ID,
      model: "sonnet",
    });
    expect(ran).toEqual([]);
  });
}

for (const [status, state, cause] of [
  ["completed", "terminado", undefined],
  ["failed", "fallido", "infraestructura"],
  ["stopped", "cancelado", "infraestructura"],
] as const) {
  test(
    `a ${status} native agent closes its assignment and keeps its report`,
    { options: { orqPath: "C:\\Program Files\\Orq\\orq.exe" } },
    async ($, on) => {
      const type = "general-purpose";
      const { ran } = fakeEngine(on, { type, prompt: "" });

      expect(await reportAgent($, type, status)).toEqual({
        text: "# Informe nativo\n\nResultado.",
        review: "none",
      });
      const payload =
        cause === undefined
          ? `{"tarea_id":"P1","proveedor":"claude","estado":"${state}","duracion_s":0.8}`
          : `{"tarea_id":"P1","proveedor":"claude","estado":"${state}","causa_fallo":"${cause}","duracion_s":0.8}`;
      expect(ran).toEqual([
        {
          argv: [
            "C:\\Program Files\\Orq\\orq.exe",
            "registrar",
            "cierre",
            `--datos=${payload}`,
          ],
          cwd: HEADER.repo,
        },
      ]);
    },
  );
}

test("native reports with an absent or malformed task prefix skip closing", async ($, on) => {
  const world = { type: "Explore", description: "", prompt: "" };
  const { ran } = fakeEngine(on, world);
  for (const description of [
    "pista [P1]",
    "[P1]",
    "[] pista",
    "[P 1] pista",
    "[P\u00851] pista",
    "[P]1] pista",
    `[${"a".repeat(81)}] pista`,
  ]) {
    world.description = description;
    expect(await reportAgent($, world.type, "completed")).toEqual({
      text: "# Informe nativo\n\nResultado.",
      review: "none",
    });
  }
  expect(ran).toEqual([]);
});

test("a nested native agent report skips closing its parent's assignment", async ($, on) => {
  const type = "Explore";
  const { ran } = fakeEngine(on, { type, prompt: "" });

  expect(await reportAgent($, type, "completed", "padre")).toEqual({
    text: "# Informe nativo\n\nResultado.",
    review: "none",
  });
  expect(ran).toEqual([]);
});

test("a native close never records a negative duration", async ($, on) => {
  const type = "general-purpose";
  const { ran } = fakeEngine(on, { type, prompt: "", startTime: 5_000 });

  await reportAgent($, type, "completed");
  expect(ran.map(({ argv }) => argv.at(-1))).toEqual([
    '--datos={"tarea_id":"P1","proveedor":"claude","estado":"terminado","duracion_s":0}',
  ]);
});

test("a provider worker report skips native closing", async ($, on) => {
  const type = "orquestador:codex";
  const { ran } = fakeEngine(on, { type, prompt: "" });

  expect(await reportAgent($, type, "completed")).toEqual({
    text: "# Informe nativo\n\nResultado.",
    review: "none",
  });
  expect(ran).toEqual([]);
});

for (const run of [{ code: 2 }, { cannotStart: true } as const]) {
  test(`a native report survives ${"code" in run ? "a failed close" : "a close that cannot start"}`, async ($, on) => {
    const type = "Explore";
    const { ran } = fakeEngine(on, { type, prompt: "", run });

    expect(await reportAgent($, type, "failed")).toEqual({
      text: "# Informe nativo\n\nResultado.",
      review: "none",
    });
    expect(ran).toHaveLength(1);
  });
}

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
    "# Informe P1\n\nhecho\n\norq lanzar: terminado (orq 0, trabajador 0, 12 s de 1800 s, meta C:\\Temp\\run 1\\meta.json)";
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

test("a quota failure reports the partial report, detail, reset and both exit codes", async ($, on) => {
  fakeEngine(on, {
    type: "orquestador:antigravity",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        { stream: "stderr", text: "aviso: trabajador interrumpido\n" },
        {
          stream: "stdout",
          text: JSON.stringify({
            estado: "fallido",
            causa_fallo: "cuota",
            detalle_error: "Cuota\r\n\u202e agotada",
            reset_cuota: "2026-12-13T20:00:00+00:00",
            codigo_salida: 0,
            timeout_s: null,
          }),
        },
      ],
      code: 1,
    },
    report: "Informe parcial.",
  });

  const { result } = await step($, AGENT_ID);

  expect(result.answer).toBe(
    "Informe parcial.\n\ndetalle: Cuota agotada\norq lanzar: fallido · causa cuota · reset 2026-12-13T20:00:00+00:00 (orq 1, trabajador 0, 12 s, meta C:\\Temp\\run 1\\meta.json)",
  );
});

test("a delivered report keeps its quota warning", async ($, on) => {
  fakeEngine(on, {
    type: "orquestador:antigravity",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        { stream: "stdout", text: '{"estado":"terminado","aviso":"cuota"}' },
      ],
    },
    report: "Informe completo.",
  });

  const { result } = await step($, AGENT_ID);

  expect(result.answer).toBe(
    "Informe completo.\n\norq lanzar: terminado · aviso cuota (orq 0, trabajador -, 12 s, meta C:\\Temp\\run 1\\meta.json)",
  );
});

for (const { name, meta, workerCode } of [
  {
    name: "without timeout_s",
    meta: '{"estado":"terminado","codigo_salida":0}',
    workerCode: 0,
  },
  {
    name: "with a text timeout_s",
    meta: '{"estado":"terminado","timeout_s":"1800"}',
    workerCode: "-",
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
      `Informe.\n\norq lanzar: terminado (orq 0, trabajador ${workerCode}, 12 s, meta C:\\Temp\\run 1\\meta.json)`,
    );
  });
}

test("exit code 2 returns diagnostics without reading an existing report", async ($, on) => {
  const { reads } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: {
      pieces: [
        { stream: "stdout", text: '{"estado":"terminado","codigo_salida":0}' },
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
    "error: unexpected argument '--progreso' found\n\norq lanzar: sin estado (orq 2, trabajador -, 12 s, meta C:\\Temp\\run 1\\meta.json)",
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
      "orq lanzar: sin estado (orq 1, trabajador -, 12 s, meta C:\\Temp\\run 1\\meta.json)",
    ].join("\n"),
  );
});

test("a prelaunch I/O failure without meta reports the inaccessible Windows path", async ($, on) => {
  const diagnostic = `error: no se pudo acceder a ${HEADER.meta}: Acceso denegado.`;
  const { reads } = fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    orq: { code: 1, pieces: [{ stream: "stderr", text: diagnostic + "\n" }] },
    report: "Informe anterior.",
  });

  const { result } = await step($, AGENT_ID);

  expect(reads).toEqual([]);
  expect(result.answer).toBe(
    `${diagnostic}\n\norq lanzar: sin estado (orq 1, trabajador -, 12 s, meta ${HEADER.meta})`,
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
    "no se encuentra el programa (orq -, trabajador -, 12 s, meta C:\\Temp\\run 1\\meta.json)",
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

test("tokens in meta appear in the status line and in stop usage", async ($, on) => {
  fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify({ ...HEADER, modelo: "gpt-6.2-sol" }),
    orq: {
      pieces: [
        {
          stream: "stdout",
          text: JSON.stringify({
            estado: "terminado",
            codigo_salida: 0,
            timeout_s: 1800,
            metadatos: {
              tokens: {
                entrada: 98887,
                salida: 6260,
                pensamiento: 2025,
                cache_leida: 919854,
                total: 105147,
              },
            },
          }),
        },
      ],
    },
    report: "# Revisión",
  });

  const { chunks, result } = await step($, AGENT_ID);

  const expectedUsage = {
    input_tokens: 98887,
    cache_read_input_tokens: 919854,
    cache_creation_input_tokens: 0,
    output_tokens: 6260,
    model: "codex/gpt-6.2-sol",
  };
  expect(result.answer).toBe(
    "# Revisión\n\norq lanzar: terminado · tokens 105147 (entrada 98887, caché 919854, salida 6260, pensamiento 2025) (orq 0, trabajador 0, 12 s de 1800 s, meta C:\\Temp\\run 1\\meta.json)",
  );
  expect(chunks.at(-1)).toEqual({
    kind: "stop",
    stopReason: "end_turn",
    usage: expectedUsage,
  });
  expect(result.usage).toEqual(expectedUsage);
});

test("heartbeat lines stream as thinking across more than 600 simulated seconds without leaking to answer", async ($, on) => {
  const heartbeats = [120, 240, 360, 480, 600, 720].map(
    (second) => `latido: ${second} s\n`,
  );
  fakeEngine(on, {
    type: "orquestador:codex",
    prompt: JSON.stringify(HEADER),
    times: [1_000, 721_000],
    orq: {
      pieces: [
        ...heartbeats.map((text) => ({ stream: "stderr" as const, text })),
        {
          stream: "stdout",
          text: '{"estado":"terminado","codigo_salida":0,"timeout_s":1800}\n',
        },
      ],
    },
    report: "Documento largo.",
  });

  const { chunks, result } = await step($, AGENT_ID);

  expect(texts(chunks, "thinking").slice(1)).toEqual(heartbeats);
  expect(result.answer).toBe(
    "Documento largo.\n\norq lanzar: terminado (orq 0, trabajador 0, 720 s de 1800 s, meta C:\\Temp\\run 1\\meta.json)",
  );
  expect(result.answer).not.toContain("latido:");
});

for (const { name, metaFile, shouldClose } of [
  { name: "missing meta", metaFile: undefined, shouldClose: true },
  {
    name: "still running meta",
    metaFile: '{"estado":"en_curso"}',
    shouldClose: true,
  },
  {
    name: "cancelled meta without cause",
    metaFile: '{"estado":"cancelado","asignacion_id":42}',
    shouldClose: true,
  },
  {
    name: "cancelled meta already closed with cause",
    metaFile:
      '{"estado":"cancelado","causa_fallo":"infraestructura","asignacion_id":42}',
    shouldClose: false,
  },
  {
    name: "finished meta already closed",
    metaFile: '{"estado":"terminado","asignacion_id":42}',
    shouldClose: false,
  },
  {
    name: "failed meta already closed without cause",
    metaFile: '{"estado":"fallido","asignacion_id":42}',
    shouldClose: false,
  },
  {
    name: "meta of another assignment",
    metaFile: '{"estado":"fallido","asignacion_id":7}',
    shouldClose: true,
  },
]) {
  test(`an aborted step with assignment handles ${name}`, async ($, on) => {
    const { ran, closed } = fakeEngine(on, {
      type: "orquestador:codex",
      prompt: JSON.stringify({ ...HEADER, asignacion: 42 }),
      times: [1_000, 13_400],
      metaFile,
      orq: { pieces: [{ stream: "stderr", text: "latido: 120 s\n" }] },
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
        (item.value.kind === "thinking" &&
          item.value.text.startsWith("latido:"))
      )
        break;
    }
    await stream.return(undefined as never);

    const expected = [
      {
        argv: ["orq", "cancelar", "--meta=C:\\Temp\\run 1\\meta.json"],
        cwd: "C:\\Repos\\mi repo",
      },
      ...(shouldClose
        ? [
            {
              argv: [
                "orq",
                "registrar",
                "cierre",
                '--datos={"asignacion_id":42,"estado":"cancelado","causa_fallo":"infraestructura","duracion_s":12.4}',
              ],
              cwd: "C:\\Repos\\mi repo",
            },
          ]
        : []),
    ];
    expect(ran).toEqual(expected);
    expect(closed).toEqual(["lanzar"]);
  });
}
