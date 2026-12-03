import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useState,
  type Dispatch,
} from "react";

import { api, isApiError } from "../api/client";
import type { SocketStatus } from "../api/runSocket";
import type { ActiveRun } from "../api/types";
import { ChatPanel } from "../features/chat/ChatPanel";
import { alertClass, cardClass } from "../features/chat/ui";
import { DataPanel } from "../features/data/DataPanel";
import { HistoryPanel } from "../features/history/HistoryPanel";
import { ProjectsPanel } from "../features/projects/ProjectsPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { ViewerPanel } from "../features/viewer/ViewerPanel";
import {
  AppContext,
  type AppContextValue,
  type ProviderList,
} from "./AppContext";
import { appReducer, initialAppState, type AppAction } from "./runState";
import { useRunSync } from "./useRunSync";

const CONNECTION_LABELS: Record<SocketStatus, string> = {
  connecting: "Conectando…",
  open: "Conectado",
  reconnecting: "Reconectando…",
  closed: "Sin conexión en vivo",
};

async function restoreActiveRun(dispatch: Dispatch<AppAction>) {
  const { activeRun } = await api.activeRun();
  if (activeRun === null) {
    return;
  }
  const { projects } = await api.projects();
  dispatch({
    type: "project.selected",
    project:
      projects.find((project) => project.id === activeRun.projectId) ?? null,
  });
  dispatch({ type: "run.opened", runId: activeRun.runId });
}

export function App() {
  const [state, dispatch] = useReducer(appReducer, initialAppState);
  const [providers, setProviders] = useState<ProviderList | null>(null);
  const [activeRun, setActiveRun] = useState<ActiveRun | null>(null);
  const [dataRevision, setDataRevision] = useState(0);
  const runState = state.activeRun?.run.state;

  const notifyError = useCallback((error: unknown) => {
    if (isApiError(error, "authentication_required")) {
      dispatch({ type: "auth.lost" });
    }
  }, []);

  useRunSync(state.activeRunId, state.activeRun, dispatch, notifyError);

  useEffect(() => {
    restoreActiveRun(dispatch).catch(notifyError);
  }, [notifyError]);

  const reloadProviders = useCallback(
    () => api.providers().then(setProviders),
    [],
  );

  useEffect(() => {
    reloadProviders().catch(notifyError);
  }, [reloadProviders, notifyError, dataRevision]);

  const refreshActiveRun = useCallback(() => {
    api
      .activeRun()
      .then((response) => setActiveRun(response.activeRun))
      .catch(notifyError);
  }, [notifyError]);

  useEffect(refreshActiveRun, [refreshActiveRun, state.activeRunId, runState]);

  const context = useMemo<AppContextValue>(
    () => ({
      state,
      providers,
      activeRun,
      dataRevision,
      selectProject: (project) =>
        dispatch({ type: "project.selected", project }),
      openRun: (runId) => dispatch({ type: "run.opened", runId }),
      openActiveRun: () => restoreActiveRun(dispatch),
      refreshActiveRun,
      reloadProviders,
      dataChanged: () => setDataRevision((revision) => revision + 1),
      notifyError,
    }),
    [
      state,
      providers,
      activeRun,
      dataRevision,
      refreshActiveRun,
      reloadProviders,
      notifyError,
    ],
  );

  return (
    <AppContext value={context}>
      <main className="mx-auto flex max-w-5xl flex-col gap-8 p-10">
        <header className="flex items-center justify-between">
          <h1 className="text-2xl font-semibold">Orquestador Desktop</h1>
          <p
            role="status"
            data-testid="socket-state"
            className="text-accent-strong"
          >
            {CONNECTION_LABELS[state.connection]}
          </p>
        </header>
        {state.authLost && (
          <p role="alert" className={`${cardClass} ${alertClass}`}>
            La sesión ha caducado. Abre de nuevo el enlace de arranque.
          </p>
        )}
        <ProjectsPanel />
        <ChatPanel />
        <ViewerPanel />
        <ProvidersPanel />
        <HistoryPanel />
        <DataPanel />
      </main>
    </AppContext>
  );
}
