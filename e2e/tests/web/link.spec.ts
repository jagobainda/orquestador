import { expect, test } from "@playwright/test";

import {
  expectedCsp,
  expectLinkedShell,
  startServer,
  stopProcessTree,
} from "../../fixtures/app";
import { createSandbox } from "../../fixtures/hosted";

test("the web UI authenticates, connects its socket and renders provider markers under the CSP", async ({
  page,
}) => {
  const sandbox = createSandbox();
  const server = await startServer(sandbox.environment);
  try {
    const violations: string[] = [];
    page.on("console", (message) => {
      if (message.text().includes("Content Security Policy")) {
        violations.push(message.text());
      }
    });
    const response = await page.goto(server.launchUrl);
    const origin = new URL(server.launchUrl).origin;
    expect(page.url()).toBe(`${origin}/`);
    expect(response?.headers()["content-security-policy"]).toBe(
      expectedCsp(origin),
    );
    expect(response?.headers()["x-content-type-options"]).toBe("nosniff");
    expect(response?.headers()["referrer-policy"]).toBe("no-referrer");
    await expectLinkedShell(page);
    expect(violations).toEqual([]);

    const reused = await page.request.get(server.launchUrl, {
      maxRedirects: 0,
    });
    expect(reused.status()).toBe(401);
  } finally {
    stopProcessTree(server.process);
    sandbox.remove();
  }
});
