import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  writeFileSync,
} from "node:fs";
import { dirname, join } from "node:path";

import { test as base, expect, type Page } from "@playwright/test";

import {
  binaries,
  repoRoot,
  startServer,
  stopProcessTree,
  temporaryDirectory,
} from "./app";

export { expect };

const INHERITED_EXCLUDED = /^(path$|claude|orq|codex|kimi)/i;
export const DEFAULTS = join(repoRoot, "crates", "orq-engine", "defaults");

const SIMULATED_BUDGET = {
  proveedor: "sim",
  fuente_cuota: "manual",
  medidor: {},
  reserva_cierre_pct: 10,
  umbral_presion_pct: 30,
};

const SIMULATED_PROVIDER = {
  id: "sim",
  nombre: "Simulado",
  habilitado: true,
  estado_verificacion: "verificado",
  integraciones: [
    {
      adaptador: "simulado",
      tipo: "simulado",
      ejecutable: "simulado",
      escritura: true,
      solo_lectura: "forzada",
    },
  ],
  orden_esfuerzos: ["bajo", "alto"],
  concurrencia_max: 2,
  timeouts_s: {
    exploracion: 60,
    implementacion: 60,
    integracion: 60,
    revision: 60,
  },
  modelo_predeterminado: "a",
  modelos: [
    {
      id: "a",
      familia: "a",
      version: "1",
      gama: "premium",
      habilitado: true,
      esfuerzos: ["bajo", "alto"],
      esfuerzo: "alto",
      presupuestos: ["sim-plan"],
    },
  ],
};

export interface Sandbox {
  dataDir: string;
  projectDir: string;
  environment: NodeJS.ProcessEnv;
  remove(): void;
}

export function createSandbox(): Sandbox {
  const root = temporaryDirectory("orq-e2e-");
  const rootPath = realpathSync.native(root.path);
  const path = (...parts: string[]) => join(rootPath, ...parts);
  const dataDir = path("datos");
  const projectDir = path("proyecto con espacios ñ");
  mkdirSync(dataDir);
  mkdirSync(projectDir);
  const inherited = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !INHERITED_EXCLUDED.test(name),
    ),
  );
  return {
    dataDir,
    projectDir,
    environment: {
      ...inherited,
      PATH: dirname(binaries.orq),
      ORQ_DATA_DIR: dataDir,
      ORQUESTADOR_SIMULADO: "1",
      ORQ_SIMULATED_BIN: binaries.worker,
      CLAUDE_CONFIG_DIR: path("vendor", "claude"),
      CODEX_HOME: path("vendor", "codex"),
      KIMI_CODE_HOME: path("vendor", "kimi"),
    },
    remove: root.remove,
  };
}

export function seedConfiguration(dataDir: string): void {
  const providers = JSON.parse(
    readFileSync(join(DEFAULTS, "proveedores.json"), "utf8"),
  );
  providers.presupuestos["sim-plan"] = SIMULATED_BUDGET;
  providers.proveedores.push(SIMULATED_PROVIDER);
  writeFileSync(
    join(dataDir, "proveedores.json"),
    JSON.stringify(providers, null, 2),
  );
  copyFileSync(join(DEFAULTS, "politica.json"), join(dataDir, "politica.json"));
}

export function runOrq(sandbox: Sandbox, args: string[]): unknown {
  const result = spawnSync(binaries.orq, args, {
    env: sandbox.environment,
    encoding: "utf8",
  });
  expect(result.status, result.stderr).toBe(0);
  return JSON.parse(result.stdout);
}

export const test = base.extend<{ app: Sandbox }>({
  app: async ({ page }, use) => {
    const sandbox = createSandbox();
    try {
      seedConfiguration(sandbox.dataDir);
      const server = await startServer(sandbox.environment);
      try {
        await page.goto(server.launchUrl);
        await use(sandbox);
      } finally {
        await stopProcessTree(server.process);
      }
    } finally {
      sandbox.remove();
    }
  },
});

export async function capture(page: Page, name: string): Promise<void> {
  const folder = process.env.ORQ_E2E_CAPTURES;
  await page.screenshot({
    path:
      folder === undefined
        ? test.info().outputPath(`${name}.png`)
        : join(folder, `${name}.png`),
    fullPage: true,
  });
}
