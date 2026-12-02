import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

import { expect, type Page } from "@playwright/test";

export const repoRoot = resolve(import.meta.dirname, "..", "..");

export function temporaryDirectory(prefix: string): {
  path: string;
  remove: () => void;
} {
  const path = mkdtempSync(join(tmpdir(), prefix));
  return {
    path,
    remove: () =>
      rmSync(path, {
        recursive: true,
        force: true,
        maxRetries: 20,
        retryDelay: 250,
      }),
  };
}

export async function freePort(): Promise<number> {
  return new Promise((done, fail) => {
    const server = createServer();
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() =>
        done(typeof address === "object" && address ? address.port : 0),
      );
    });
  });
}

export function stopProcessTree(child: ChildProcess): void {
  if (child.pid === undefined || child.exitCode !== null) {
    return;
  }
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
    });
  } else {
    child.kill("SIGKILL");
  }
}

export async function startServer(
  dataDir: string,
): Promise<{ launchUrl: string; process: ChildProcess }> {
  const binary = join(
    repoRoot,
    "target",
    "debug",
    process.platform === "win32" ? "orq-server.exe" : "orq-server",
  );
  const child = spawn(binary, ["--port", "0"], {
    env: { ...process.env, ORQ_DATA_DIR: dataDir },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const lines = createInterface({ input: child.stdout! });
  const launchUrl = await new Promise<string>((done, fail) => {
    child.once("exit", (code) =>
      fail(new Error(`orq-server terminó con código ${code}`)),
    );
    lines.once("line", (line) => done(line.replace(/^URL: /, "")));
  });
  expect(launchUrl).toMatch(
    /^http:\/\/127\.0\.0\.1:\d+\/auth\?token=[0-9a-f]{32}$/,
  );
  return { launchUrl, process: child };
}

export function expectedCsp(origin: string): string {
  const port = new URL(origin).port;
  return `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' ws://127.0.0.1:${port}; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'`;
}

export function rgbFromHex(hex: string): string {
  const value = Number.parseInt(hex.slice(1), 16);
  return `rgb(${(value >> 16) & 255}, ${(value >> 8) & 255}, ${value & 255})`;
}

export async function expectLinkedShell(page: Page): Promise<void> {
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
  const providers = (await page.evaluate(async () => {
    const response = await fetch("/api/v1/providers");
    return response.json();
  })) as { providers: { color: string }[] };
  expect(providers.providers.length).toBeGreaterThan(0);
  const marker = page.getByTestId("provider-marker").first();
  await expect(marker).toHaveCSS(
    "background-color",
    rgbFromHex(providers.providers[0].color),
  );
}
