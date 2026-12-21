import type { TurnUsage } from "claude-code";

export const ROLES = [
  "exploracion",
  "implementacion",
  "integracion",
  "revision",
] as const;

export type Header = {
  modelo: string;
  rol: (typeof ROLES)[number];
  repo: string;
  meta: string;
  salida: string;
  esfuerzo?: string;
  briefs?: string[];
  scratch?: string;
  add_dir?: string[];
  asignacion?: number;
  timeout?: number;
  solo_lectura?: boolean;
  politica?: string;
};

export type Launch = { header: Header; stdinBrief?: string };

export type LaunchTokens = {
  input?: number;
  output?: number;
  thinking?: number;
  cacheRead?: number;
  total?: number;
};

type LaunchMeta = {
  state?: string;
  cause?: string;
  warning?: string;
  detail?: string;
  reset?: string;
  workerCode?: number;
  timeout?: number;
  assignmentId?: number;
  tokens?: LaunchTokens;
};

export type Outcome = LaunchMeta & {
  report: string;
  diagnostics: string[];
  code: number | null;
  failure?: string;
  seconds: number;
  meta: string;
};

type Rule = {
  isRequired?: true;
  check: (value: unknown) => boolean;
  expected: string;
};

const CONTROLS =
  /[\u0000-\u001f\u007f-\u009f\u200e\u200f\u202a-\u202e\u2066-\u2069]/g;

const hasControl = (value: unknown) =>
  typeof value === "string" && value.search(CONTROLS) !== -1;

const isText = (value: unknown): value is string =>
  typeof value === "string" && value.trim() !== "";
const isAbsolutePath = (value: unknown) =>
  isText(value) && /^(?:[A-Za-z]:[\\/]|[\\/]{2}|\/)/.test(value);
const isLocalAbsolutePath = (value: unknown) =>
  isText(value) && /^(?:[A-Za-z]:[\\/]|\/(?![\\/]))/.test(value);
const isInteger = (value: unknown): value is number => Number.isInteger(value);
const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const listOf = (check: (value: unknown) => boolean) => (value: unknown) =>
  Array.isArray(value) && value.every(check);

const absolutePath: Rule = {
  check: isAbsolutePath,
  expected: "una ruta absoluta",
};

const RULES: Record<keyof Header, Rule> = {
  modelo: { isRequired: true, check: isText, expected: "un texto" },
  rol: {
    isRequired: true,
    check: (value) => (ROLES as readonly unknown[]).includes(value),
    expected: `${ROLES.slice(0, -1).join(", ")} o ${ROLES.at(-1)}`,
  },
  repo: { ...absolutePath, isRequired: true },
  meta: { ...absolutePath, isRequired: true },
  salida: { ...absolutePath, isRequired: true },
  esfuerzo: { check: isText, expected: "un texto" },
  briefs: {
    check: listOf(isAbsolutePath),
    expected: "una lista de rutas absolutas",
  },
  scratch: { check: isText, expected: "una ruta" },
  add_dir: { check: listOf(isText), expected: "una lista de rutas" },
  asignacion: { check: isInteger, expected: "un entero" },
  timeout: { check: isInteger, expected: "un entero de segundos" },
  solo_lectura: {
    check: (value) => typeof value === "boolean",
    expected: "true o false",
  },
  politica: { check: isLocalAbsolutePath, expected: "una ruta absoluta local" },
};

function headerProblems(fields: Record<string, unknown>) {
  const unknown = Object.keys(fields)
    .filter((key) => !Object.hasOwn(RULES, key))
    .map((key) => `clave desconocida «${key}»`);
  const invalid = Object.entries(RULES).flatMap(([key, rule]) => {
    const value = fields[key];
    if (value === undefined)
      return rule.isRequired ? [`falta la clave obligatoria «${key}»`] : [];
    if (hasControl(value) || (Array.isArray(value) && value.some(hasControl)))
      return [`«${key}» contiene caracteres de control`];
    return rule.check(value) ? [] : [`«${key}» debe ser ${rule.expected}`];
  });
  return [...unknown, ...invalid];
}

function parseFields(line: string): Record<string, unknown> | undefined {
  try {
    const value: unknown = JSON.parse(line);
    return isRecord(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

export function parsePrompt(prompt: string): Launch | { error: string } {
  const newline = prompt.indexOf("\n");
  const firstLine = newline === -1 ? prompt : prompt.slice(0, newline);
  const rest = newline === -1 ? "" : prompt.slice(newline + 1);
  const fields = parseFields(firstLine);
  if (fields === undefined) {
    return {
      error:
        "orquestador: la primera línea del prompt debe ser una cabecera JSON de una sola línea",
    };
  }
  const problems = headerProblems(fields);
  const header = fields as Header;
  const stdinBrief = rest.trim() === "" ? undefined : rest;
  if (
    problems.length === 0 &&
    (header.briefs ?? []).length === 0 &&
    stdinBrief === undefined
  ) {
    problems.push(
      "falta el brief: indica «briefs» o escribe el bloque de pista tras la cabecera",
    );
  }
  if (problems.length > 0)
    return { error: `orquestador: cabecera no válida: ${problems.join("; ")}` };
  return stdinBrief === undefined ? { header } : { header, stdinBrief };
}

const option = (name: string, value: string | number | undefined) =>
  value === undefined ? [] : [`--${name}=${value}`];

export function launchArgv(
  orq: string,
  provider: string,
  { header, stdinBrief }: Launch,
) {
  return [
    orq,
    ...option("politica", header.politica),
    "lanzar",
    "--sin-sandbox-autorizado",
    "--orquestador=claude",
    `--proveedor=${provider}`,
    `--modelo=${header.modelo}`,
    `--rol=${header.rol}`,
    `--repo=${header.repo}`,
    `--meta=${header.meta}`,
    `--salida=${header.salida}`,
    ...option("scratch", header.scratch),
    ...(header.add_dir ?? []).flatMap((dir) => option("add-dir", dir)),
    ...(header.briefs ?? []).flatMap((brief) => option("brief", brief)),
    ...option("brief", stdinBrief === undefined ? undefined : "-"),
    ...option("asignacion", header.asignacion),
    ...option("timeout", header.timeout),
    ...(header.solo_lectura === true ? ["--solo-lectura"] : []),
    "--progreso",
  ];
}

export const cancelArgv = (orq: string, header: Header) => [
  orq,
  "cancelar",
  `--meta=${header.meta}`,
];

export const closeArgv = (orq: string, data: Record<string, unknown>) => [
  orq,
  "registrar",
  "cierre",
  `--datos=${JSON.stringify(data)}`,
];

export const rowLabel = (provider: string, header: Header) =>
  [provider, header.modelo, header.esfuerzo]
    .filter((part) => part !== undefined)
    .join(" · ");

export function readEquivalent(stdout: string) {
  const model = parseFields(stdout)?.equivalente_claude;
  if (
    model === "fable" ||
    model === "opus" ||
    model === "sonnet" ||
    model === "haiku"
  )
    return model;
  return undefined;
}

function metaText(value: unknown) {
  if (typeof value !== "string") return undefined;
  const line = value
    .replace(CONTROLS, " ")
    .split(/\p{White_Space}+/u)
    .filter(Boolean)
    .join(" ");
  if (line === "") return undefined;
  const characters = Array.from(line);
  return characters.length <= 300
    ? line
    : characters.slice(0, 300).join("") + "…";
}

const metaNumber = (value: unknown) =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined;

const metaToken = (value: unknown) =>
  isInteger(value) && value >= 0 ? value : undefined;

function readTokens(metadata: unknown): LaunchTokens | undefined {
  if (!isRecord(metadata) || !isRecord(metadata.tokens)) return undefined;
  const raw = metadata.tokens;
  const tokens: LaunchTokens = {
    input: metaToken(raw.entrada),
    output: metaToken(raw.salida),
    thinking: metaToken(raw.pensamiento),
    cacheRead: metaToken(raw.cache_leida),
    total: metaToken(raw.total),
  };
  return Object.values(tokens).some((value) => value !== undefined)
    ? tokens
    : undefined;
}

export function readMeta(stdout: string): LaunchMeta {
  const meta = parseFields(stdout);
  if (meta === undefined) return {};
  return {
    state: metaText(meta.estado),
    cause: metaText(meta.causa_fallo),
    warning: metaText(meta.aviso),
    detail: metaText(meta.detalle_error),
    reset: metaText(meta.reset_cuota),
    workerCode: metaNumber(meta.codigo_salida),
    timeout: metaNumber(meta.timeout_s),
    assignmentId: isInteger(meta.asignacion_id)
      ? meta.asignacion_id
      : undefined,
    tokens: readTokens(meta.metadatos),
  };
}

function formatTokens(tokens?: LaunchTokens) {
  if (tokens === undefined) return "";
  const parts = [
    tokens.input === undefined ? undefined : `entrada ${tokens.input}`,
    tokens.cacheRead === undefined ? undefined : `caché ${tokens.cacheRead}`,
    tokens.output === undefined ? undefined : `salida ${tokens.output}`,
    tokens.thinking === undefined
      ? undefined
      : `pensamiento ${tokens.thinking}`,
  ].filter((part): part is string => part !== undefined);
  const total =
    tokens.total ??
    (tokens.input !== undefined && tokens.output !== undefined
      ? tokens.input + tokens.output
      : undefined);
  const detail = parts.length === 0 ? "" : `(${parts.join(", ")})`;
  const summary = [total, detail]
    .filter((part) => part !== undefined && part !== "")
    .join(" ");
  return summary === "" ? "" : ` · tokens ${summary}`;
}

export function turnUsage(
  provider: string,
  model: string,
  tokens?: LaunchTokens,
): TurnUsage | null {
  if (
    tokens === undefined ||
    (tokens.input === undefined &&
      tokens.output === undefined &&
      tokens.cacheRead === undefined)
  )
    return null;
  return {
    input_tokens: tokens.input ?? 0,
    cache_read_input_tokens: tokens.cacheRead ?? 0,
    cache_creation_input_tokens: 0,
    output_tokens: tokens.output ?? 0,
    model: `${provider}/${model}`,
  };
}

export function finalText(outcome: Outcome) {
  const state =
    outcome.failure === undefined
      ? outcome.state
      : `no arrancó: ${outcome.failure.replace(/\s+/g, " ").trim()}`;
  const diagnostics =
    outcome.state === undefined ? outcome.diagnostics.join("\n") : "";
  const cause = outcome.cause === undefined ? "" : ` · causa ${outcome.cause}`;
  const warning =
    outcome.warning === undefined ? "" : ` · aviso ${outcome.warning}`;
  const reset = outcome.reset === undefined ? "" : ` · reset ${outcome.reset}`;
  const tokens = formatTokens(outcome.tokens);
  const limit = outcome.timeout === undefined ? "" : ` de ${outcome.timeout} s`;
  const summary = `orq lanzar: ${state ?? "sin estado"}${cause}${warning}${reset}${tokens} (orq ${outcome.code ?? "-"}, trabajador ${outcome.workerCode ?? "-"}, ${outcome.seconds} s${limit}, meta ${outcome.meta})`;
  const status =
    outcome.detail === undefined
      ? summary
      : `detalle: ${outcome.detail}\n${summary}`;
  return [outcome.report.trim(), diagnostics, status]
    .filter((part) => part !== "")
    .join("\n\n");
}
