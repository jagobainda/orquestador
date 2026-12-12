import { createContext, use } from "react";

import type { Provider } from "../api/types";

export interface ProviderList {
  providers: Provider[];
  etag: string;
}

export interface AppContextValue {
  providers: ProviderList | null;
  reloadProviders(): Promise<void>;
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
