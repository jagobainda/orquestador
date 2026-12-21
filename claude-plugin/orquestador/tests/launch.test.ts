import { describe, expect, test } from "claude-code/testing";
import {
  finalText,
  launchArgv,
  parsePrompt,
  readMeta,
  rowLabel,
  turnUsage,
} from "../hooks/launch";
import type { Launch } from "../hooks/launch";

const BASE = {
  modelo: "gpt-5.5",
  rol: "implementacion",
  repo: "C:\\Repos\\mi repo",
  meta: "C:\\Temp\\run 1\\meta.json",
  salida: "C:\\Temp\\run 1\\informe.md",
};

const prompt = (fields: Record<string, unknown>, brief = "") =>
  `${JSON.stringify(fields)}${brief === "" ? "" : `\n${brief}`}`;

const launched = (text: string) => {
  const parsed = parsePrompt(text);
  if ("error" in parsed) throw new Error(parsed.error);
  return parsed;
};

const rejection = (text: string) => {
  const parsed = parsePrompt(text);
  return "error" in parsed ? parsed.error : undefined;
};

describe("parsePrompt", () => {
  test("a first line that is not JSON is refused", () => {
    expect(rejection("lanza codex por favor\n## Pista")).toStartWith(
      "orquestador: ",
    );
    expect(rejection("[1, 2]\nbrief")).toStartWith(
      "orquestador: la primera línea",
    );
    expect(rejection("")).toStartWith("orquestador: ");
  });

  test("an unknown key is named", () => {
    expect(
      rejection(prompt({ ...BASE, briefs: ["C:\\b.md"], proveedor: "kimi" })),
    ).toBe("orquestador: cabecera no válida: clave desconocida «proveedor»");
  });

  test("a wrong type is named with what was expected", () => {
    expect(rejection(prompt({ ...BASE, rol: "arquitecto" }, "pista"))).toBe(
      "orquestador: cabecera no válida: «rol» debe ser exploracion, implementacion, integracion o revision",
    );
    expect(rejection(prompt({ ...BASE, timeout: "600" }, "pista"))).toContain(
      "«timeout» debe ser un entero",
    );
    expect(
      rejection(prompt({ ...BASE, solo_lectura: "sí" }, "pista")),
    ).toContain("«solo_lectura» debe ser");
    expect(
      rejection(prompt({ ...BASE, repo: "relativo\\repo" }, "pista")),
    ).toContain("«repo» debe ser una ruta absoluta");
    expect(rejection(prompt({ ...BASE, briefs: ["brief.md"] }))).toContain(
      "«briefs» debe ser una lista de rutas absolutas",
    );
    for (const politica of [
      "politica.json",
      "-politica.json",
      "",
      7,
      "\\\\servidor\\share\\politica.json",
      "//servidor/share/politica.json",
      "/\\servidor\\share\\politica.json",
      "\\\\.\\CON",
      "\\\\?\\C:\\politica.json",
    ]) {
      expect(rejection(prompt({ ...BASE, politica }, "pista"))).toBe(
        "orquestador: cabecera no válida: «politica» debe ser una ruta absoluta local",
      );
    }
  });

  test("a missing required key is named", () => {
    const { salida: _salida, ...withoutOutput } = BASE;
    expect(rejection(prompt(withoutOutput, "pista"))).toBe(
      "orquestador: cabecera no válida: falta la clave obligatoria «salida»",
    );
  });

  test("header text and list entries reject C0, C1 and bidi controls", () => {
    const controls = [
      "\x00",
      "\r",
      "\n",
      "\x1b",
      "\x1f",
      "\x7f",
      "\x80",
      "\x9f",
      "\u200e",
      "\u200f",
      "\u202a",
      "\u202e",
      "\u2066",
      "\u2069",
    ];
    for (const control of controls) {
      const fields = {
        modelo: `gpt${control}-5.5`,
        rol: `implementacion${control}`,
        repo: BASE.repo + control,
        briefs: ["C:\\b.md" + control],
        add_dir: ["C:\\extra" + control],
        politica: "C:\\politica.json" + control,
      };
      for (const [field, value] of Object.entries(fields)) {
        expect(rejection(prompt({ ...BASE, [field]: value }, "pista"))).toBe(
          `orquestador: cabecera no válida: «${field}» contiene caracteres de control`,
        );
      }
    }
  });

  test("a header without briefs nor brief text is refused", () => {
    expect(rejection(prompt(BASE))).toContain("falta el brief");
    expect(rejection(prompt({ ...BASE, briefs: [] }, "  \n  "))).toContain(
      "falta el brief",
    );
  });

  test("the text after the first line is the stdin brief, kept as written", () => {
    expect(launched(prompt(BASE, "## Pista\n- hacer algo\n"))).toEqual({
      header: BASE,
      stdinBrief: "## Pista\n- hacer algo\n",
    });
    expect(launched(prompt({ ...BASE, briefs: ["C:\\b.md"] }))).toEqual({
      header: { ...BASE, briefs: ["C:\\b.md"] },
    });
  });
});

describe("launchArgv", () => {
  const full: Launch = {
    header: {
      ...BASE,
      rol: "implementacion",
      modelo: "--modelo-raro",
      esfuerzo: "high",
      briefs: ["C:\\Temp\\briefs\\comun.md", "C:\\Temp\\mis briefs\\pista.md"],
      scratch: "C:\\Temp\\scratch dir",
      add_dir: ["C:\\Otro dir", "D:\\datos"],
      asignacion: 42,
      timeout: 1800,
      solo_lectura: true,
      politica: "C:\\Temp\\copia de\\politica.json",
    },
    stdinBrief: "pista",
  };

  for (const provider of ["codex", "antigravity", "kimi"]) {
    test(`every option goes as --key=value for ${provider}`, () => {
      expect(
        launchArgv("C:\\Program Files\\Orquestador\\orq.exe", provider, full),
      ).toEqual([
        "C:\\Program Files\\Orquestador\\orq.exe",
        "--politica=C:\\Temp\\copia de\\politica.json",
        "lanzar",
        "--sin-sandbox-autorizado",
        "--orquestador=claude",
        `--proveedor=${provider}`,
        "--modelo=--modelo-raro",
        "--rol=implementacion",
        "--repo=C:\\Repos\\mi repo",
        "--meta=C:\\Temp\\run 1\\meta.json",
        "--salida=C:\\Temp\\run 1\\informe.md",
        "--scratch=C:\\Temp\\scratch dir",
        "--add-dir=C:\\Otro dir",
        "--add-dir=D:\\datos",
        "--brief=C:\\Temp\\briefs\\comun.md",
        "--brief=C:\\Temp\\mis briefs\\pista.md",
        "--brief=-",
        "--asignacion=42",
        "--timeout=1800",
        "--solo-lectura",
        "--progreso",
      ]);
    });
  }

  test("a local policy path with quotes and spaces stays one argument", () => {
    for (const politica of [
      "C:\\Temp\\\"otra\" 'politica' final.json",
      "/tmp/copia de/'politica'.json",
    ]) {
      const argv = launchArgv(
        "orq",
        "codex",
        launched(prompt({ ...BASE, politica }, "pista")),
      );
      expect(argv.slice(0, 3)).toEqual([
        "orq",
        `--politica=${politica}`,
        "lanzar",
      ]);
      expect(argv.filter((item) => item.includes("politica"))).toEqual([
        `--politica=${politica}`,
      ]);
    }
  });

  test("optional flags are left out when absent", () => {
    expect(
      launchArgv("orq", "kimi", {
        header: { ...BASE, rol: "revision", briefs: ["/tmp/b.md"] },
      }),
    ).toEqual([
      "orq",
      "lanzar",
      "--sin-sandbox-autorizado",
      "--orquestador=claude",
      "--proveedor=kimi",
      "--modelo=gpt-5.5",
      "--rol=revision",
      "--repo=C:\\Repos\\mi repo",
      "--meta=C:\\Temp\\run 1\\meta.json",
      "--salida=C:\\Temp\\run 1\\informe.md",
      "--brief=/tmp/b.md",
      "--progreso",
    ]);
  });
});

describe("rowLabel", () => {
  test("provider, model and effort, effort only when given", () => {
    expect(
      rowLabel("codex", { ...BASE, rol: "revision", esfuerzo: "high" }),
    ).toBe("codex · gpt-5.5 · high");
    expect(rowLabel("kimi", { ...BASE, rol: "revision" })).toBe(
      "kimi · gpt-5.5",
    );
  });
});

describe("readMeta", () => {
  test("normalizes whitespace and controls in every displayed text field", () => {
    const text =
      "\tuno\x00\x1fdos\x7f\x80\x9ftres\u200e\u200fcuatro\u202a\u202b\u202c\u202d\u202ecinco\u2066\u2067\u2068\u2069seis\u2003\r\n";
    const clean = "uno dos tres cuatro cinco seis";
    expect(
      readMeta(
        JSON.stringify({
          estado: text,
          causa_fallo: text,
          aviso: text,
          detalle_error: text,
          reset_cuota: text,
          codigo_salida: 0,
          timeout_s: 1800,
        }),
      ),
    ).toEqual({
      state: clean,
      cause: clean,
      warning: clean,
      detail: clean,
      reset: clean,
      workerCode: 0,
      timeout: 1800,
    });
  });

  test("cuts after 300 Unicode characters and appends an ellipsis", () => {
    const boundary = "á".repeat(299) + "🔎";
    expect(
      readMeta(
        JSON.stringify({ detalle_error: boundary + " fuera", aviso: boundary }),
      ),
    ).toEqual({ detail: boundary + "…", warning: boundary });
  });

  test("ignores typed mismatches and invalid JSON", () => {
    expect(
      readMeta(
        '{"estado":null,"causa_fallo":0,"aviso":[],"detalle_error":{},"reset_cuota":true,"codigo_salida":"0","timeout_s":"1800","asignacion_id":"42","metadatos":{"tokens":{"entrada":-1,"salida":1.5,"pensamiento":"2","cache_leida":null,"total":true}}}',
      ),
    ).toEqual({});
    expect(readMeta("[{}]")).toEqual({});
    expect(
      readMeta(
        '{"estado":" \\r\\n","causa_fallo":"","detalle_error":"\\u200e"}',
      ),
    ).toEqual({});
    expect(readMeta('{"estado":')).toEqual({});
  });

  test("reads valid token counts and assignment id from meta", () => {
    expect(
      readMeta(
        JSON.stringify({
          estado: "terminado",
          asignacion_id: 42,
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
      ),
    ).toEqual({
      state: "terminado",
      assignmentId: 42,
      tokens: {
        input: 98887,
        output: 6260,
        thinking: 2025,
        cacheRead: 919854,
        total: 105147,
      },
    });
  });
});

describe("tokens formatting and usage", () => {
  test("finalText formats full and partial tokens and omits the block when absent", () => {
    const base = {
      state: "terminado",
      report: "",
      diagnostics: [],
      code: 0,
      workerCode: 0,
      timeout: 1800,
      seconds: 12,
      meta: BASE.meta,
    };
    expect(
      finalText({
        ...base,
        tokens: {
          input: 98887,
          output: 6260,
          thinking: 2025,
          cacheRead: 919854,
          total: 105147,
        },
      }),
    ).toBe(
      `orq lanzar: terminado · tokens 105147 (entrada 98887, caché 919854, salida 6260, pensamiento 2025) (orq 0, trabajador 0, 12 s de 1800 s, meta ${BASE.meta})`,
    );
    expect(
      finalText({
        ...base,
        tokens: { input: 1000, output: 200 },
      }),
    ).toBe(
      `orq lanzar: terminado · tokens 1200 (entrada 1000, salida 200) (orq 0, trabajador 0, 12 s de 1800 s, meta ${BASE.meta})`,
    );
    expect(finalText(base)).toBe(
      `orq lanzar: terminado (orq 0, trabajador 0, 12 s de 1800 s, meta ${BASE.meta})`,
    );
  });

  test("turnUsage maps token counts and returns null without usage counts", () => {
    expect(
      turnUsage("codex", "gpt-6.2-sol", {
        input: 98887,
        output: 6260,
        thinking: 2025,
        cacheRead: 919854,
        total: 105147,
      }),
    ).toEqual({
      input_tokens: 98887,
      cache_read_input_tokens: 919854,
      cache_creation_input_tokens: 0,
      output_tokens: 6260,
      model: "codex/gpt-6.2-sol",
    });
    expect(
      turnUsage("kimi", "kimi-code/k3.1-pro", { input: 1000, output: 200 }),
    ).toEqual({
      input_tokens: 1000,
      cache_read_input_tokens: 0,
      cache_creation_input_tokens: 0,
      output_tokens: 200,
      model: "kimi/kimi-code/k3.1-pro",
    });
    expect(turnUsage("codex", "gpt-6.2-sol", undefined)).toBeNull();
    expect(turnUsage("codex", "gpt-6.2-sol", { total: 500 })).toBeNull();
  });
});
