import type { AppContextValue } from "./AppContext";
import { initialAppState } from "./runState";

export function appContextStub(
  overrides: Partial<AppContextValue> = {},
): AppContextValue {
  return {
    state: initialAppState,
    providers: null,
    activeRun: null,
    dataRevision: 0,
    selectProject: () => undefined,
    openRun: () => undefined,
    openActiveRun: () => Promise.resolve(),
    refreshActiveRun: () => undefined,
    reloadProviders: () => Promise.resolve(),
    dataChanged: () => undefined,
    notifyError: () => undefined,
    ...overrides,
  };
}
