import type { AppContextValue } from "./AppContext";

export function appContextStub(
  overrides: Partial<AppContextValue> = {},
): AppContextValue {
  return {
    providers: null,
    reloadProviders: () => Promise.resolve(),
    notifyError: () => undefined,
    ...overrides,
  };
}
