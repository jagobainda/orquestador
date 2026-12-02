import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

import { chromium, expect, test, type Browser } from "@playwright/test";

import {
  expectedCsp,
  expectLinkedShell,
  freePort,
  repoRoot,
  stopProcessTree,
  targetDir,
} from "../../fixtures/app";
import { createSandbox } from "../../fixtures/hosted";

const desktopExecutable = join(targetDir, "release", "orquestador-desktop.exe");
const appRoot = /^http:\/\/127\.0\.0\.1:\d+\/$/;
const realFolders = ["com.orquestador.desktop", "OrquestadorDesktop"].map(
  (name) => join(process.env.LOCALAPPDATA ?? "", name),
);

test.skip(process.platform !== "win32", "WebView2 solo existe en Windows");

test.beforeAll(() => {
  test.setTimeout(1_800_000);
  const command = "npm --prefix web run tauri:build";
  const result = spawnSync(command, {
    cwd: repoRoot,
    stdio: "inherit",
    shell: true,
  });
  expect(result.status, command).toBe(0);
});

async function responds(endpoint: string): Promise<boolean> {
  try {
    return (await fetch(`${endpoint}/json/version`)).ok;
  } catch {
    return false;
  }
}

async function waitForDebugger(
  endpoint: string,
  app: ChildProcess,
): Promise<void> {
  const deadline = Date.now() + 30_000;
  while (!(await responds(endpoint))) {
    if (app.exitCode !== null) {
      throw new Error(
        `Orquestador Desktop terminó con código ${app.exitCode} antes de abrir la ventana. Si ya hay otra instancia abierta, ciérrala: la instancia única enfoca la existente y cierra la de prueba.`,
      );
    }
    if (Date.now() > deadline) {
      throw new Error(
        "WebView2 no abrió el puerto de depuración en 30 s (ADR 0022).",
      );
    }
    await delay(250);
  }
}

function pages(browser: Browser) {
  return browser.contexts().flatMap((context) => context.pages());
}

function closeMainWindow(pid: number): void {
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
  expect(result.stdout.trim()).toBe("True");
}

test("the desktop window serves the app on loopback, keeps navigation inside it and closes cleanly", async () => {
  test.setTimeout(120_000);
  const absentFolders = realFolders.filter((folder) => !existsSync(folder));
  const sandbox = createSandbox();
  const debugPort = await freePort();
  const endpoint = `http://127.0.0.1:${debugPort}`;
  const app = spawn(desktopExecutable, [], {
    env: {
      ...sandbox.environment,
      WEBVIEW2_USER_DATA_FOLDER: join(dirname(sandbox.dataDir), "webview2"),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${debugPort}`,
    },
    stdio: "ignore",
  });
  try {
    await waitForDebugger(endpoint, app);
    const browser = await chromium.connectOverCDP(endpoint);
    try {
      const findPage = () =>
        pages(browser).find((candidate) => appRoot.test(candidate.url()));
      await expect.poll(() => Boolean(findPage())).toBe(true);
      const page = findPage()!;
      const origin = new URL(page.url()).origin;
      const violations: string[] = [];
      page.on("console", (message) => {
        if (message.text().includes("Content Security Policy")) {
          violations.push(message.text());
        }
      });

      await test.step("serves the authenticated shell under the CSP", async () => {
        const response = await page.reload();
        expect(response?.headers()["content-security-policy"]).toBe(
          expectedCsp(origin),
        );
        await expectLinkedShell(page);
        const capabilities = await page.evaluate(async () => {
          const response = await fetch("/api/v1/capabilities");
          return { status: response.status, body: await response.json() };
        });
        expect(capabilities).toMatchObject({
          status: 200,
          body: { nativeFolderPicker: true },
        });
        expect((await fetch(`${origin}/api/v1/capabilities`)).status).toBe(401);
      });

      await test.step("captures the window at its fixed size", async () => {
        expect(
          await page.evaluate(() => [window.innerWidth, window.innerHeight]),
        ).toEqual([1280, 820]);
        await page.screenshot({
          path: test.info().outputPath("escritorio.png"),
          scale: "css",
        });
      });

      await test.step("blocks navigation away from the app origin", async () => {
        await page.evaluate(() => {
          document.documentElement.dataset.probe = "same-document";
        });
        const port = new URL(origin).port;
        for (const target of [
          "https://example.com/",
          `http://localhost:${port}/`,
        ]) {
          await page.evaluate((url) => {
            window.location.href = url;
          }, target);
          await page.waitForTimeout(1_000);
          expect(page.url()).toBe(`${origin}/`);
        }
        expect(
          await page.evaluate(() => document.documentElement.dataset.probe),
        ).toBe("same-document");
      });

      await test.step("denies new windows", async () => {
        const before = pages(browser).length;
        for (const target of ["https://example.com/", `${origin}/`]) {
          expect(
            await page.evaluate((url) => window.open(url) === null, target),
          ).toBe(true);
        }
        await page.waitForTimeout(1_000);
        expect(pages(browser).length).toBe(before);
      });

      await test.step("exports the data as a blob download", async () => {
        const download = page.waitForEvent("download");
        await page
          .getByRole("region", { name: "Datos" })
          .getByRole("button", { name: "Exportar datos" })
          .click();
        const archive = await download;
        expect(archive.url()).toMatch(/^blob:/);
        expect(archive.suggestedFilename()).toMatch(
          /^orquestador-datos-\d{4}-\d{2}-\d{2}\.zip$/,
        );
        const archivePath = test.info().outputPath(archive.suggestedFilename());
        await archive.saveAs(archivePath);
        expect(readFileSync(archivePath).subarray(0, 2).toString()).toBe("PK");
        expect(page.url()).toBe(`${origin}/`);
      });

      expect(violations).toEqual([]);
    } finally {
      await browser.close();
    }

    await test.step("closing the window without an active run ends the app", async () => {
      closeMainWindow(app.pid!);
      await expect.poll(() => app.exitCode, { timeout: 15_000 }).toBe(0);
      await expect
        .poll(() => responds(endpoint), { timeout: 15_000 })
        .toBe(false);
    });
  } finally {
    stopProcessTree(app);
    sandbox.remove();
  }
  for (const folder of absentFolders) {
    expect(existsSync(folder), folder).toBe(false);
  }
});
