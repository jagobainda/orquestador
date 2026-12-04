import { spawnSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  writeFileSync,
} from "node:fs";
import { delimiter, dirname, join } from "node:path";

import { test as base, expect, type Page } from "@playwright/test";

import {
  binaries,
  repoRoot,
  startServer,
  stopProcessTree,
  temporaryDirectory,
} from "./app";
import { host, readHostLaunches, writeScript, type Step } from "./fakeHost";

export { expect };

const INHERITED_EXCLUDED = /^(path$|claude|orq|codex|kimi)/i;
const DEFAULTS = join(repoRoot, "crates", "orq-engine", "defaults");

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
      ejecutable: "python",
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
  scriptPath: string;
  logPath: string;
  argvPath: string;
  environment: NodeJS.ProcessEnv;
  gate(name: string): Gate;
  remove(): void;
}

export interface Gate {
  step: Step;
  open(): void;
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
    scriptPath: path("guion.txt"),
    logPath: path("stdin.jsonl"),
    argvPath: path("argv.txt"),
    environment: {
      ...inherited,
      PATH: [dirname(binaries.host), dirname(binaries.orq)].join(delimiter),
      ORQ_DATA_DIR: dataDir,
      ORQUESTADOR_SIMULADO: "1",
      ORQ_SIMULATED_BIN: binaries.worker,
      ORQ_FAKE_HOST_SCRIPT: path("guion.txt"),
      ORQ_FAKE_HOST_LOG: path("stdin.jsonl"),
      ORQ_FAKE_HOST_ARGV: path("argv.txt"),
      CLAUDE_CONFIG_DIR: path("vendor", "claude"),
      CODEX_HOME: path("vendor", "codex"),
      KIMI_CODE_HOME: path("vendor", "kimi"),
    },
    gate: (name) => ({
      step: host.gate(path(name)),
      open: () => writeFileSync(path(name), ""),
    }),
    remove: root.remove,
  };
}

export function hostLaunches(sandbox: Sandbox): string[][] {
  return readHostLaunches(sandbox.argvPath);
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

export interface App extends Sandbox {
  origin: string;
  script(steps: Step[]): void;
}

export const test = base.extend<{ app: App }>({
  app: async ({ page }, use) => {
    const sandbox = createSandbox();
    try {
      seedConfiguration(sandbox.dataDir);
      const server = await startServer(sandbox.environment);
      try {
        await page.goto(server.launchUrl);
        await use({
          ...sandbox,
          origin: new URL(server.launchUrl).origin,
          script: (steps) => writeScript(sandbox.scriptPath, steps),
        });
      } finally {
        await stopProcessTree(server.process);
      }
    } finally {
      sandbox.remove();
    }
  },
});

export async function openProject(page: Page, path: string): Promise<void> {
  await page.getByLabel("Carpeta del proyecto").fill(path);
  await page.getByRole("button", { name: "Abrir", exact: true }).click();
  await expect(page.getByRole("button", { name: path })).toHaveAttribute(
    "aria-current",
    "true",
  );
}

export function promptField(page: Page) {
  return page.getByRole("textbox", { name: "Prompt del orquestador" });
}

export function modelField(page: Page) {
  return page.getByRole("combobox", { name: "Modelo del orquestador" });
}

export function runTree(page: Page) {
  return page.getByRole("tree", { name: "Árbol de subagentes" });
}

export function orchestratorButton(page: Page) {
  return page.getByRole("button", {
    name: /^Orquestador( \d+ pendientes?)?$/,
  });
}

export function chatDialog(page: Page) {
  return page.getByRole("dialog", { name: "Conversación del orquestador" });
}

export async function launchFromStart(
  page: Page,
  prompt: string,
  model?: string,
): Promise<void> {
  await promptField(page).fill(prompt);
  if (model !== undefined) {
    await modelField(page).selectOption(model);
  }
  await page.getByRole("button", { name: "Iniciar orquestador" }).click();
  await expect(runTree(page)).toBeVisible();
}

export async function startRun(
  page: Page,
  app: App,
  prompt: string,
  model?: string,
): Promise<void> {
  await openProject(page, app.projectDir);
  await launchFromStart(page, prompt, model);
}

export async function openConversation(page: Page) {
  await orchestratorButton(page).click();
  await expect(chatDialog(page)).toBeVisible();
  return chatDialog(page);
}

export function conversation(page: Page) {
  return page.getByRole("log", { name: "Mensajes de la conversación" });
}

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
