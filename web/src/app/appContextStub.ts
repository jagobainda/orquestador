import type { AppContextValue } from "./AppContext";
import { initialAppState } from "./runState";

export function appContextStub(
  overrides: Partial<AppContextValue> = {},
): AppContextValue {
  return {
    state: initialAppState,
    providers: null,
    dataRevision: 0,
    selectProject: () => undefined,
    openRun: () => undefined,
    openActiveRun: () => Promise.resolve(),
    reloadProviders: () => Promise.resolve(),
    dataChanged: () => undefined,
    notifyError: () => undefined,
    ...overrides,
  };
}
