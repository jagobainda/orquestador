import { describe, expect, test } from "claude-code/testing";
import { launchArgv, parsePrompt, rowLabel } from "../hooks/launch";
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
    },
    stdinBrief: "pista",
  };

  for (const provider of ["codex", "antigravity", "kimi"]) {
    test(`every option goes as --key=value for ${provider}`, () => {
      expect(
        launchArgv("C:\\Program Files\\Orquestador\\orq.exe", provider, full),
      ).toEqual([
        "C:\\Program Files\\Orquestador\\orq.exe",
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
