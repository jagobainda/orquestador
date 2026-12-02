import { useEffect, useState } from "react";

import { api, openRunSocket } from "../api/client";
import type { Provider } from "../api/types";
import { ChatPanel } from "../features/chat/ChatPanel";
import { DataPanel } from "../features/data/DataPanel";
import { HistoryPanel } from "../features/history/HistoryPanel";
import { ProjectsPanel } from "../features/projects/ProjectsPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { ViewerPanel } from "../features/viewer/ViewerPanel";

const PLACEHOLDER_RUN_ID = "00000000-0000-0000-0000-000000000000";

type SocketState = "connecting" | "open" | "closed";

const SOCKET_LABELS: Record<SocketState, string> = {
  connecting: "Conectando…",
  open: "Conectado",
  closed: "Desconectado",
};

export function App() {
  const [providers, setProviders] = useState<Provider[]>([]);
  const [socketState, setSocketState] = useState<SocketState>("connecting");

  useEffect(() => {
    api
      .providers()
      .then((response) => setProviders(response.providers))
      .catch(() => setProviders([]));
  }, []);

  useEffect(() => {
    const socket = openRunSocket(PLACEHOLDER_RUN_ID, 0, () => undefined);
    socket.addEventListener("open", () => setSocketState("open"));
    socket.addEventListener("close", () => setSocketState("closed"));
    return () => socket.close();
  }, []);

  return (
    <main className="mx-auto flex max-w-5xl flex-col gap-8 p-10">
      <header className="flex items-center justify-between">
        <h1 className="text-2xl font-semibold">Orquestador Desktop</h1>
        <p data-testid="socket-state" className="text-accent-strong">
          {SOCKET_LABELS[socketState]}
        </p>
      </header>
      <ProjectsPanel />
      <ChatPanel />
      <ViewerPanel />
      <ProvidersPanel providers={providers} />
      <HistoryPanel />
      <DataPanel />
    </main>
  );
}
