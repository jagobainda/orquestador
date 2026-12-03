import type { Page, WebSocketRoute } from "@playwright/test";

import { fetchApi } from "../../fixtures/app";
import { host } from "../../fixtures/fakeHost";
import {
  capture,
  chatDialog,
  conversation,
  expect,
  openConversation,
  startRun,
  test,
} from "../../fixtures/hosted";

async function storedEvents(page: Page): Promise<string> {
  const { activeRuns } = (await fetchApi(page, "/active-runs")).body as {
    activeRuns: { runId: string }[];
  };
  const stored = await fetchApi(
    page,
    `/runs/${activeRuns[0].runId}/events?after=0&limit=500`,
  );
  return JSON.stringify((stored.body as { events: unknown[] }).events);
}

async function send(page: Page, text: string): Promise<void> {
  const dialog = chatDialog(page);
  await dialog
    .getByRole("textbox", { name: "Mensaje para el orquestador" })
    .fill(text);
  await dialog.getByRole("button", { name: "Enviar" }).click();
}

test("replays missed frames after a dropped socket and a reload without gaps or duplicates", async ({
  page,
  app,
}) => {
  const delivered: number[] = [];
  const sockets: WebSocketRoute[] = [];
  let holding = false;
  await page.routeWebSocket(/\/api\/v1\/runs\/[^/]+\/ws/, (socket) => {
    sockets.push(socket);
    if (holding) {
      return;
    }
    const server = socket.connectToServer();
    server.onMessage((frame) => {
      delivered.push(JSON.parse(String(frame)).seq);
      socket.send(frame);
    });
  });
  app.script([
    ...host.initialize(),
    ...host.firstTurn("Respuesta 1."),
    ...host.turnEnd(),
    ...host.followUp("Respuesta 2."),
    ...host.followUp("Respuesta 3."),
    ...host.followUp("Respuesta 4."),
    ...host.stayOpen(),
  ]);
  const messages = conversation(page).getByRole("listitem");
  const expected = [
    "TúInicia.",
    "SistemaSkill orquestador cargada.",
    "OrquestadorRespuesta 1.",
  ];

  await startRun(page, app, "Inicia.");
  await openConversation(page);
  await expect(messages).toHaveText(expected);
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");

  holding = true;
  await sockets.at(-1)!.close();
  await expect.poll(() => sockets.length).toBe(2);
  await send(page, "Mensaje 2.");
  await expect.poll(() => storedEvents(page)).toContain("Respuesta 2.");
  await expect(messages).toHaveText(expected);

  holding = false;
  await sockets.at(-1)!.close();
  await expect.poll(() => sockets.length).toBe(3);
  expected.push("TúMensaje 2.", "OrquestadorRespuesta 2.");
  await expect(messages).toHaveText(expected);

  await send(page, "Mensaje 3.");
  expected.push("TúMensaje 3.", "OrquestadorRespuesta 3.");
  await expect(messages).toHaveText(expected);

  await page.reload();
  await openConversation(page);
  await expect(messages).toHaveText(expected);
  await expect(page.getByTestId("socket-state")).toHaveText("Conectado");
  await send(page, "Mensaje 4.");
  expected.push("TúMensaje 4.", "OrquestadorRespuesta 4.");
  await expect(messages).toHaveText(expected);
  await capture(page, "reconexion");

  const unique = [...new Set(delivered)].sort((left, right) => left - right);
  expect(unique.length).toBeGreaterThan(0);
  expect(unique).toEqual(
    Array.from({ length: unique.length }, (_, index) => unique[0] + index),
  );
});
