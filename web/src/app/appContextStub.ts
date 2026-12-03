import type { AppContextValue } from "./AppContext";
import { initialAppState } from "./runState";

export function appContextStub(
  overrides: Partial<AppContextValue> = {},
): AppContextValue {
  return {
    state: initialAppState,
    providers: null,
    activeRuns: [],
    dataRevision: 0,
    selectProject: () => undefined,
    openRun: () => undefined,
    closeRun: () => undefined,
    refreshActiveRuns: () => undefined,
    reloadProviders: () => Promise.resolve(),
    dataChanged: () => undefined,
    notifyError: () => undefined,
    ...overrides,
  };
}
