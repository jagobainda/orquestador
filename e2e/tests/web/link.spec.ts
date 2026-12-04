import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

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
    await stopProcessTree(server.process);
    sandbox.remove();
  }
});

test("another loopback port the browser visits gets no credential and a new tab must relaunch", async ({
  page,
}) => {
  const sandbox = createSandbox();
  const server = await startServer(sandbox.environment);
  const received: { url?: string; cookie?: string }[] = [];
  const attacker = createServer((request, response) => {
    received.push({ url: request.url, cookie: request.headers.cookie });
    response.setHeader("content-type", "text/html");
    response.end(
      "<script>fetch('/steal', { credentials: 'include' })</script>",
    );
  });
  await new Promise<void>((done) => attacker.listen(0, "127.0.0.1", done));
  try {
    await page.goto(server.launchUrl);
    const origin = new URL(server.launchUrl).origin;
    await expectLinkedShell(page);

    const { port } = attacker.address() as AddressInfo;
    await page.goto(`http://127.0.0.1:${port}/`);
    await expect
      .poll(() => received.some(({ url }) => url === "/steal"))
      .toBe(true);
    expect(received.filter(({ cookie }) => cookie !== undefined)).toEqual([]);
    expect((await fetch(`${origin}/api/v1/projects`)).status).toBe(401);

    const tab = await page.context().newPage();
    await tab.goto(`${origin}/`);
    await expect(
      tab.getByText(
        "La sesión ha caducado. Abre de nuevo el enlace de arranque.",
      ),
    ).toBeVisible();
  } finally {
    attacker.close();
    await stopProcessTree(server.process);
    sandbox.remove();
  }
});
