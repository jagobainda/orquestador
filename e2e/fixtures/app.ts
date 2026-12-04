import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import {
  existsSync,
  lstatSync,
  mkdtempSync,
  readdirSync,
  rmSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

import { expect, type Page } from "@playwright/test";

export const repoRoot = resolve(import.meta.dirname, "..", "..");

export const targetDir =
  process.env.CARGO_TARGET_DIR ?? join(repoRoot, "target");

export const fakeTargetDir = join(targetDir, "e2e");

function executable(directory: string, name: string): string {
  return join(directory, process.platform === "win32" ? `${name}.exe` : name);
}

export const binaries = {
  server: executable(join(targetDir, "debug"), "orq-server"),
  orq: executable(join(targetDir, "debug"), "orq"),
  host: executable(join(fakeTargetDir, "debug"), "claude"),
  worker: executable(join(fakeTargetDir, "debug"), "fake-worker"),
};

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

export function tree(root: string): string[] | null {
  if (!existsSync(root)) {
    return null;
  }
  return readdirSync(root, { recursive: true, encoding: "utf8" })
    .sort()
    .map((relative) => {
      const stats = lstatSync(join(root, relative));
      return `${relative} ${stats.isDirectory() ? "dir" : stats.size} ${stats.mtimeMs}`;
    });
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

export async function stopProcessTree(child: ChildProcess): Promise<void> {
  if (
    child.pid === undefined ||
    child.exitCode !== null ||
    child.signalCode !== null
  ) {
    return;
  }
  const exited = once(child, "exit");
  if (process.platform === "win32") {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], {
      stdio: "ignore",
    });
  } else {
    child.kill("SIGKILL");
  }
  await exited;
}

export async function startServer(
  environment: NodeJS.ProcessEnv,
  executable = binaries.server,
  args = ["--port", "0"],
): Promise<{ launchUrl: string; process: ChildProcess }> {
  const child = spawn(executable, args, {
    env: environment,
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

export async function fetchApi(
  page: Page,
  path: string,
): Promise<{ status: number; body: unknown }> {
  return page.evaluate(async (path) => {
    const response = await fetch(`/api/v1${path}`, {
      headers: { "X-Orq-Session": sessionStorage.getItem("orq-session") ?? "" },
    });
    return { status: response.status, body: await response.json() };
  }, path);
}

export async function expectLinkedShell(page: Page): Promise<void> {
  await expect(page.getByTestId("socket-state")).toHaveText(
    "Sin conexión en vivo",
  );
  const providers = (await fetchApi(page, "/providers")).body as {
    providers: { color: string }[];
  };
  expect(providers.providers.length).toBeGreaterThan(0);
  const marker = page.getByTestId("provider-marker").first();
  await expect(marker).toHaveCSS(
    "background-color",
    rgbFromHex(providers.providers[0].color),
  );
}
