import {
  useCallback,
  useEffect,
  useMemo,
  useReducer,
  useState,
  type Dispatch,
} from "react";

import { api, isApiError } from "../api/client";
import type { ActiveRun } from "../api/types";
import { ChatPanel } from "../features/chat/ChatPanel";
import { alertClass, cardClass } from "../features/chat/ui";
import { DataPanel } from "../features/data/DataPanel";
import { HistoryPanel } from "../features/history/HistoryPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import { ViewerPanel } from "../features/viewer/ViewerPanel";
import {
  AppContext,
  type AppContextValue,
  type ProviderList,
} from "./AppContext";
import { useSection } from "./navigation";
import { appReducer, initialAppState, type AppAction } from "./runState";
import { Sidebar } from "./Sidebar";
import { useRunSync } from "./useRunSync";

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

const SINGLE_VIEW = "max-w-5xl";

export function App() {
  const [state, dispatch] = useReducer(appReducer, initialAppState);
  const [providers, setProviders] = useState<ProviderList | null>(null);
  const [activeRun, setActiveRun] = useState<ActiveRun | null>(null);
  const [dataRevision, setDataRevision] = useState(0);
  const section = useSection();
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
      <div className="flex h-screen">
        <Sidebar section={section} connection={state.connection} />
        <main className="flex min-w-0 flex-1 flex-col gap-8 overflow-y-auto p-8">
          {state.authLost && (
            <p role="alert" className={`${cardClass} ${alertClass}`}>
              La sesión ha caducado. Abre de nuevo el enlace de arranque.
            </p>
          )}
          <div
            hidden={section !== "conversacion"}
            className="grid gap-8 lg:min-h-0 lg:flex-1 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] lg:grid-rows-1"
          >
            <ChatPanel />
            <ViewerPanel />
          </div>
          <div hidden={section !== "proveedores"} className={SINGLE_VIEW}>
            <ProvidersPanel />
          </div>
          <div hidden={section !== "historico"} className={SINGLE_VIEW}>
            <HistoryPanel />
          </div>
          <div hidden={section !== "datos"} className={SINGLE_VIEW}>
            <DataPanel />
          </div>
        </main>
      </div>
    </AppContext>
  );
}
