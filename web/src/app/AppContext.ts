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
  activeRun: ActiveRun | null;
  dataRevision: number;
  selectProject(project: Project | null): void;
  openRun(runId: string | null): void;
  openActiveRun(): Promise<void>;
  refreshActiveRun(): void;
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
