import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { dirname, extname, join } from "node:path";

import { expect, test } from "@playwright/test";

import { binaries, repoRoot, tree } from "../../fixtures/app";
import {
  createSandbox,
  runOrq,
  seedConfiguration,
  type Sandbox,
} from "../../fixtures/hosted";

const skillDir = join(repoRoot, "skill", "orquestador");
const helpCache = new Map<string, string>();

interface Selection {
  seleccion_id: number;
  elegido: {
    proveedor: string;
    modelo: string;
    esfuerzo: string;
    adaptador: string;
  };
}

function skillFiles(): string[] {
  return readdirSync(skillDir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name));
}

function citedCommands(markdown: string): string[] {
  const inline = [...markdown.matchAll(/`(orq [^`\n]+)`/g)].map(
    (match) => match[1],
  );
  const fenced = [...markdown.matchAll(/^\s*```[^\n]*\n([\s\S]*?)^\s*```/gm)]
    .flatMap((match) => match[1].split("\n"))
    .map((line) => line.trim())
    .filter((line) => line.startsWith("orq "));
  return [...inline, ...fenced];
}

function tokens(command: string): string[] {
  return command
    .replace(/<[^>]*>/g, "<valor>")
    .replace(/[[\]]/g, " ")
    .replace(/\s{2,}\(.*\)$/, "")
    .match(/"[^"]*"|\S+/g)!
    .slice(1);
}

function isLiteral(token: string): boolean {
  return !/[<>"…]|\.\.\./.test(token);
}

function help(subcommand: string): string {
  if (!helpCache.has(subcommand)) {
    const result = spawnSync(binaries.orq, [subcommand, "--help"], {
      encoding: "utf8",
    });
    expect(result.status, `orq ${subcommand} --help`).toBe(0);
    helpCache.set(subcommand, result.stdout);
  }
  return helpCache.get(subcommand)!;
}

function mentions(text: string, word: string): boolean {
  const escaped = word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(^|[\\s{,])${escaped}($|[\\s},])`, "m").test(text);
}

function unknownArguments(command: string): string[] {
  const [subcommand, ...rest] = tokens(command);
  const usage = help(subcommand);
  const firstOption = rest.findIndex((token) => token.startsWith("--"));
  const positionals = firstOption < 0 ? rest : rest.slice(0, firstOption);
  const unknown = positionals
    .filter(isLiteral)
    .flatMap((token) => token.split("|"))
    .filter((word) => !mentions(usage, word));
  rest.forEach((token, index) => {
    if (!token.startsWith("--")) {
      return;
    }
    const line = usage
      .split("\n")
      .find((candidate) => new RegExp(`${token}(?![\\w-])`).test(candidate));
    if (!line) {
      unknown.push(token);
      return;
    }
    const choices = line.match(/\{([^}]+)\}/)?.[1].split(",");
    const value = rest[index + 1];
    if (choices && value && isLiteral(value) && !value.startsWith("--")) {
      unknown.push(
        ...value
          .split("|")
          .filter((choice) => !choices.includes(choice))
          .map((choice) => `${token} ${choice}`),
      );
    }
  });
  return unknown;
}

function writeJson(path: string, value: unknown): string {
  writeFileSync(path, JSON.stringify(value));
  return path;
}

function withEnvironment(
  sandbox: Sandbox,
  overrides: NodeJS.ProcessEnv,
): Sandbox {
  return {
    ...sandbox,
    environment: { ...sandbox.environment, ...overrides },
  };
}

test("the skill is Markdown only and every cited orq command matches the CLI help", () => {
  const files = skillFiles();
  expect(files.filter((file) => extname(file) !== ".md")).toEqual([]);
  const commands = new Set(
    files.flatMap((file) => citedCommands(readFileSync(file, "utf8"))),
  );
  expect(commands.size).toBeGreaterThanOrEqual(50);
  for (const command of commands) {
    expect.soft(unknownArguments(command), command).toEqual([]);
  }
});

test("worker briefs resolve one accessible path per required skill", () => {
  const briefPath = "plantillas/brief.md";
  for (const file of ["SKILL.md", briefPath, "referencias/cli.md"]) {
    const markdown = readFileSync(join(skillDir, file), "utf8");
    expect
      .soft(markdown, file)
      .toMatch(
        /una sola ruta absoluta por skill obligatoria [^.\n]+sin alternativas/,
      );
    expect
      .soft(markdown, file)
      .toContain(
        "`always`, más `checklist` y `security-audit` cuando correspondan",
      );
    expect.soft(markdown, file).toContain("la del proveedor del trabajador");
    expect
      .soft(markdown, file)
      .toMatch(
        /Antigravity o Kimi en solo lectura \(revisión o exploración\)[^.\n]+`add_dir` el directorio de cada ruta/,
      );
    expect
      .soft(markdown, file)
      .toContain("Antigravity ya añade `~/.claude/skills`");
    expect
      .soft(markdown, file)
      .toMatch(
        /Declara explícitamente los directorios que falten[^.\n]+`~\/\.agents\/skills`/,
      );
  }

  const brief = readFileSync(join(skillDir, briefPath), "utf8");
  expect(brief).not.toMatch(/en Codex u otros entornos/i);
  for (const skill of ["always", "checklist", "security-audit"]) {
    const paths = brief.match(new RegExp(`${skill}[/\\\\]SKILL\\.md`, "gi"));
    expect.soft(paths ?? [], skill).toHaveLength(1);
    expect.soft(brief, skill).toContain(`<ruta absoluta de ${skill}/SKILL.md`);
  }
});

test("workers report their build caches for the orchestrator to clean up", () => {
  for (const file of ["SKILL.md", "plantillas/brief.md"]) {
    const markdown = readFileSync(join(skillDir, file), "utf8");
    expect
      .soft(markdown, file)
      .toMatch(
        /cachés y salidas escribibles de build [^.\n]+`<scratch>\/cache\/<ID-tarea>\/`/,
      );
    expect
      .soft(markdown, file)
      .toMatch(/(?:declara|Declara)[^.\n]+informe y no las borr(?:a|es)/);
    expect
      .soft(markdown, file)
      .toMatch(
        /El orquestador las borra al cerrar, después de confirmar que [^.\n]+procesos[^.\n]+terminaron/,
      );
    expect
      .soft(markdown, file)
      .toContain("anota en `estado.md` las que no pueda borrar");
  }
});

test("a simulated orchestrator follows the skill sequence and migrates an older skill copy", () => {
  const sandbox = createSandbox();
  const target = createSandbox();
  try {
    seedConfiguration(sandbox.dataDir);
    const orq = (...args: string[]) => runOrq(sandbox, args);
    const scratch = join(dirname(sandbox.dataDir), "scratch");
    mkdirSync(scratch);
    const capacity = join(scratch, "capacidad.json");

    expect(orq("validar")).toMatchObject({ ok: true });
    orq("capacidad", "--orquestador", "sim/a", "--capacidad", capacity);
    orq(
      "cuota",
      "--presupuesto",
      "sim-plan",
      "--restante",
      "80",
      "--fuente",
      "panel",
      "--capacidad",
      capacity,
    );
    orq(
      "registrar",
      "ejecucion",
      "--datos",
      JSON.stringify({
        id: "E1",
        orquestador_proveedor: "sim",
        orquestador_modelo: "a",
        scratchpad: scratch,
      }),
    );
    const task = writeJson(join(scratch, "T1.json"), {
      id: "T1",
      rol: "implementacion",
      categorias: ["implementacion"],
      complejidad: 2,
      criticidad: "media",
      verificable: true,
      reversible: true,
    });
    const selection = orq(
      "seleccionar",
      "--tarea",
      task,
      "--capacidad",
      capacity,
      "--ejecucion",
      "E1",
      "--registrar",
    ) as Selection;
    expect(selection.elegido).toMatchObject({ proveedor: "sim" });
    const { modelo, esfuerzo, adaptador } = selection.elegido;
    const { asignacion_id } = orq(
      "registrar",
      "asignacion",
      "--datos",
      JSON.stringify({
        ejecucion_id: "E1",
        tarea_id: "T1",
        proveedor: "sim",
        modelo,
        esfuerzo,
        adaptador,
        seleccion_id: selection.seleccion_id,
      }),
    ) as { asignacion_id: number };
    const plan = writeJson(join(scratch, "plan.json"), {
      tareas: [
        {
          id: "T1",
          fase: "pistas",
          estado: "en_curso",
          archivos: ["src/app.ts"],
          solo_lectura: false,
          modelo: `sim/${modelo}`,
          sesion: "T1",
        },
      ],
    });
    expect(orq("validar-plan", plan)).toMatchObject({ errores: [] });

    const brief = join(scratch, "T1.md");
    writeFileSync(brief, "Encargo T1: ñandú\nSALIDA=0");
    const report = join(scratch, "T1.informe.md");
    expect(
      orq(
        "lanzar",
        "--proveedor",
        "sim",
        "--modelo",
        modelo,
        "--rol",
        "implementacion",
        "--repo",
        sandbox.projectDir,
        "--salida",
        report,
        "--brief",
        brief,
        "--meta",
        join(scratch, "T1.meta.json"),
        "--asignacion",
        String(asignacion_id),
      ),
    ).toMatchObject({ estado: "terminado", codigo_salida: 0 });
    expect(readFileSync(report, "utf8")).toContain("Encargo T1: ñandú");

    orq(
      "registrar",
      "evaluacion",
      "--datos",
      JSON.stringify({
        asignacion_id,
        fuente: "objetiva",
        confianza: 0.9,
        resultado: "exito",
        calidad: 0.9,
        pruebas_ok: 1,
        pruebas_fallidas: 0,
      }),
    );
    orq(
      "registrar",
      "fin-ejecucion",
      "--datos",
      JSON.stringify({ id: "E1", estado: "cerrada" }),
    );
    const history = orq("historial", "--json");
    expect(history).toEqual([
      expect.objectContaining({ proveedor: "sim", estado: "terminado" }),
    ]);
    expect(orq("stats", "--json")).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ categoria: "implementacion", tareas: 1 }),
      ]),
    );

    const legacy = dirname(target.dataDir);
    const home = join(legacy, "home");
    const localAppData = join(legacy, "local");
    const clones = [".claude", ".agents"].map((root) =>
      join(home, root, "skills", "orquestador"),
    );
    for (const clone of clones) {
      mkdirSync(clone, { recursive: true });
      writeFileSync(join(clone, "SKILL.md"), "# orquestador anterior\n");
      for (const name of [
        "proveedores.json",
        "politica.json",
        "historico.sqlite3",
      ]) {
        copyFileSync(join(sandbox.dataDir, name), join(clone, name));
      }
    }
    mkdirSync(join(localAppData, "orquestador"), { recursive: true });
    copyFileSync(
      join(sandbox.dataDir, "historico.sqlite3"),
      join(localAppData, "orquestador", "historico.sqlite3"),
    );
    const sources = tree(home);
    const migrating = withEnvironment(target, {
      USERPROFILE: home,
      LOCALAPPDATA: localAppData,
    });

    const migration = runOrq(migrating, ["migrar", "--desde", clones[0]]) as {
      ok: boolean;
      cambiado: boolean;
      avisos: string[];
    };
    expect(migration).toMatchObject({ ok: true, cambiado: true });
    expect(
      clones.every((clone) =>
        migration.avisos.some((warning) =>
          warning.includes(join(clone, "historico.sqlite3")),
        ),
      ),
    ).toBe(true);
    expect(runOrq(migrating, ["validar"])).toMatchObject({ ok: true });
    expect(runOrq(migrating, ["historial", "--json"])).toEqual(history);
    expect(runOrq(migrating, ["migrar", "--desde", clones[0]])).toMatchObject({
      ok: true,
      cambiado: false,
    });
    expect(tree(home)).toEqual(sources);
  } finally {
    target.remove();
    sandbox.remove();
  }
});
