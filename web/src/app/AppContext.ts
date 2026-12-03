import { createContext, use } from "react";

import type { ActiveRun, Project, Provider } from "../api/types";
import type { AppState } from "./runState";

export interface ProviderList {
  providers: Provider[];
  etag: string;
}

export interface AppContextValue {
  state: AppState;
  providers: ProviderList | null;
  activeRuns: ActiveRun[];
  dataRevision: number;
  selectProject(project: Project | null): void;
  openRun(projectId: string, runId: string): void;
  closeRun(projectId: string): void;
  refreshActiveRuns(): void;
  reloadProviders(): Promise<void>;
  dataChanged(): void;
  notifyError(error: unknown): void;
}

export const AppContext = createContext<AppContextValue | null>(null);

export function useApp(): AppContextValue {
  const value = use(AppContext);
  if (value === null) {
    throw new Error("useApp necesita AppContext.");
  }
  return value;
}
