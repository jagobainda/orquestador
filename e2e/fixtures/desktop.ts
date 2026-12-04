import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { dirname, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

import type { Browser } from "@playwright/test";

import { freePort, stopProcessTree } from "./app";
import type { Sandbox } from "./hosted";

const appRoot = /^http:\/\/127\.0\.0\.1:\d+\/$/;

export async function responds(endpoint: string): Promise<boolean> {
  try {
    return (await fetch(`${endpoint}/json/version`)).ok;
  } catch {
    return false;
  }
}

export async function startDesktop(
  executable: string,
  sandbox: Sandbox,
): Promise<{ app: ChildProcess; endpoint: string }> {
  const debugPort = await freePort();
  const endpoint = `http://127.0.0.1:${debugPort}`;
  const app = spawn(executable, [], {
    env: {
      ...sandbox.environment,
      WEBVIEW2_USER_DATA_FOLDER: join(dirname(sandbox.dataDir), "webview2"),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${debugPort}`,
    },
    stdio: "ignore",
  });
  const deadline = Date.now() + 30_000;
  while (!(await responds(endpoint))) {
    if (app.exitCode !== null) {
      throw new Error(
        `Orquestador Desktop terminó con código ${app.exitCode} antes de abrir la ventana. Si ya hay otra instancia abierta, ciérrala: la instancia única enfoca la existente y cierra la de prueba.`,
      );
    }
    if (Date.now() > deadline) {
      await stopProcessTree(app);
      throw new Error(
        "WebView2 no abrió el puerto de depuración en 30 s (ADR 0022).",
      );
    }
    await delay(250);
  }
  return { app, endpoint };
}

export function pages(browser: Browser) {
  return browser.contexts().flatMap((context) => context.pages());
}

export function appPage(browser: Browser) {
  return pages(browser).find((page) => appRoot.test(page.url()));
}

export function closeMainWindow(pid: number): boolean {
  const result = spawnSync(
    "powershell",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      `(Get-Process -Id ${pid}).CloseMainWindow()`,
    ],
    { encoding: "utf8" },
  );
  return result.stdout.trim() === "True";
}
