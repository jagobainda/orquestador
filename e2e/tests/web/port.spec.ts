import { spawnSync } from "node:child_process";
import { createServer, type Server } from "node:net";

import { expect, test } from "@playwright/test";

import {
  binaries,
  expectLinkedShell,
  startServer,
  stopProcessTree,
} from "../../fixtures/app";
import { createSandbox } from "../../fixtures/hosted";

const DEFAULT_PORT = 4317;

async function holdDefaultPort(): Promise<Server> {
  const blocker = createServer();
  await new Promise<void>((done) => {
    blocker.once("error", () => done());
    blocker.listen(DEFAULT_PORT, "127.0.0.1", done);
  });
  return blocker;
}

test("falls back to a free port when 4317 is taken and fails when that port is explicit", async ({
  page,
}) => {
  const blocker = await holdDefaultPort();
  const fallback = createSandbox();
  const explicit = createSandbox();
  try {
    expect(fallback.environment.ORQ_PORT).toBeUndefined();
    const server = await startServer(fallback.environment, binaries.server, []);
    try {
      expect(new URL(server.launchUrl).port).not.toBe(String(DEFAULT_PORT));
      await page.goto(server.launchUrl);
      await expectLinkedShell(page);
    } finally {
      await stopProcessTree(server.process);
    }

    const refused = spawnSync(
      binaries.server,
      ["--port", String(DEFAULT_PORT)],
      { env: explicit.environment, encoding: "utf8", timeout: 30_000 },
    );
    expect(refused.status).toBe(1);
    expect(refused.stdout).toBe("");
    expect(refused.stderr).toContain(
      `No se pudo abrir el puerto ${DEFAULT_PORT} en 127.0.0.1.`,
    );
  } finally {
    blocker.close();
    fallback.remove();
    explicit.remove();
  }
});
