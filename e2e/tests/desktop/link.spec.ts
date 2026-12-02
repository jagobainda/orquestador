import { spawn } from "node:child_process";
import { join } from "node:path";

import { chromium, expect, test } from "@playwright/test";

import {
  expectedCsp,
  expectLinkedShell,
  freePort,
  repoRoot,
  stopProcessTree,
} from "../../fixtures/app";

test("the desktop webview opens the embedded server and renders provider markers under the CSP", async () => {
  test.skip(process.platform !== "win32", "WebView2 solo existe en Windows");
  const dataDir = test.info().outputPath("data");
  const profileDir = test.info().outputPath("webview2");
  const debugPort = await freePort();
  const app = spawn(
    join(repoRoot, "target", "release", "orquestador-desktop.exe"),
    [],
    {
      env: {
        ...process.env,
        ORQ_DATA_DIR: dataDir,
        WEBVIEW2_USER_DATA_FOLDER: profileDir,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${debugPort}`,
      },
      stdio: "ignore",
    },
  );
  try {
    const endpoint = `http://127.0.0.1:${debugPort}`;
    await expect
      .poll(
        async () => {
          try {
            return (await fetch(`${endpoint}/json/version`)).ok;
          } catch {
            return false;
          }
        },
        { timeout: 30_000 },
      )
      .toBe(true);
    const browser = await chromium.connectOverCDP(endpoint);
    try {
      const appPage = async () =>
        browser
          .contexts()
          .flatMap((context) => context.pages())
          .find((candidate) =>
            /^http:\/\/127\.0\.0\.1:\d+\/$/.test(candidate.url()),
          );
      await expect
        .poll(async () => Boolean(await appPage()), { timeout: 30_000 })
        .toBe(true);
      const page = (await appPage())!;
      const violations: string[] = [];
      page.on("console", (message) => {
        if (message.text().includes("Content Security Policy")) {
          violations.push(message.text());
        }
      });
      const response = await page.reload();
      expect(response?.headers()["content-security-policy"]).toBe(
        expectedCsp(new URL(page.url()).origin),
      );
      await expectLinkedShell(page);
      expect(violations).toEqual([]);
      await page.screenshot({ path: test.info().outputPath("desktop.png") });
    } finally {
      await browser.close();
    }
  } finally {
    stopProcessTree(app);
  }
});
