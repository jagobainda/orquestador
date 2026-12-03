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
import { ConversationSection } from "../features/chat/ConversationSection";
import { alertClass, cardClass } from "../features/chat/ui";
import { DataPanel } from "../features/data/DataPanel";
import { HistoryPanel } from "../features/history/HistoryPanel";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import {
  AppContext,
  type AppContextValue,
  type ProviderList,
} from "./AppContext";
import { useSection } from "./navigation";
import { RunSync } from "./RunSync";
import {
  appReducer,
  initialAppState,
  visibleRun,
  type AppAction,
  type RunEntry,
} from "./runState";
import { Sidebar } from "./Sidebar";

async function selectLatestActiveProject(dispatch: Dispatch<AppAction>) {
  const latest = (await api.activeRuns()).activeRuns.at(-1);
  if (latest === undefined) {
    return;
  }
  const { projects } = await api.projects();
  dispatch({
    type: "project.selected",
    project:
      projects.find((project) => project.id === latest.projectId) ?? null,
  });
}

const SINGLE_VIEW = "max-w-5xl";

export function App() {
  const [state, dispatch] = useReducer(appReducer, initialAppState);
  const [providers, setProviders] = useState<ProviderList | null>(null);
  const [activeRuns, setActiveRuns] = useState<ActiveRun[]>([]);
  const [dataRevision, setDataRevision] = useState(0);
  const section = useSection();
  const entries = Object.values(state.runs).filter(
    (entry): entry is RunEntry => entry !== undefined,
  );
  const runsKey = entries
    .map((entry) => `${entry.runId}:${entry.projection?.run.state}`)
    .join(" ");

  const notifyError = useCallback((error: unknown) => {
    if (isApiError(error, "authentication_required")) {
      dispatch({ type: "auth.lost" });
    }
  }, []);

  useEffect(() => {
    selectLatestActiveProject(dispatch).catch(notifyError);
  }, [notifyError]);

  const reloadProviders = useCallback(
    () => api.providers().then(setProviders),
    [],
  );

  useEffect(() => {
    reloadProviders().catch(notifyError);
  }, [reloadProviders, notifyError, dataRevision]);

  const refreshActiveRuns = useCallback(() => {
    api
      .activeRuns()
      .then((response) => {
        setActiveRuns(response.activeRuns);
        dispatch({ type: "runs.restored", activeRuns: response.activeRuns });
      })
      .catch(notifyError);
  }, [notifyError]);

  useEffect(refreshActiveRuns, [refreshActiveRuns, runsKey]);

  const context = useMemo<AppContextValue>(
    () => ({
      state,
      providers,
      activeRuns,
      dataRevision,
      selectProject: (project) =>
        dispatch({ type: "project.selected", project }),
      openRun: (projectId, runId) =>
        dispatch({ type: "run.opened", projectId, runId }),
      closeRun: (projectId) => dispatch({ type: "run.closed", projectId }),
      refreshActiveRuns,
      reloadProviders,
      dataChanged: () => setDataRevision((revision) => revision + 1),
      notifyError,
    }),
    [
      state,
      providers,
      activeRuns,
      dataRevision,
      refreshActiveRuns,
      reloadProviders,
      notifyError,
    ],
  );

  return (
    <AppContext value={context}>
      <div className="flex h-screen">
        {entries.map((entry) => (
          <RunSync
            key={entry.runId}
            runId={entry.runId}
            projection={entry.projection}
            dispatch={dispatch}
            notifyError={notifyError}
          />
        ))}
        <Sidebar
          section={section}
          connection={visibleRun(state)?.connection ?? "closed"}
        />
        <main className="flex min-w-0 flex-1 flex-col gap-8 overflow-y-auto p-8">
          {state.authLost && (
            <p role="alert" className={`${cardClass} ${alertClass}`}>
              La sesión ha caducado. Abre de nuevo el enlace de arranque.
            </p>
          )}
          <div
            hidden={section !== "conversacion"}
            className="flex min-h-0 flex-1 flex-col"
          >
            <ConversationSection visible={section === "conversacion"} />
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
