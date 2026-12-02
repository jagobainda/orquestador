import { createContext, use } from "react";

import type { Project } from "../api/types";
import type { AppState } from "./runState";

export interface AppContextValue {
  state: AppState;
  selectProject(project: Project | null): void;
  openRun(runId: string | null): void;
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
