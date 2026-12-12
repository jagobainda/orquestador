import { useCallback, useEffect, useMemo, useState } from "react";

import { api, isApiError } from "../api/client";
import { ProvidersPanel } from "../features/providers/ProvidersPanel";
import {
  AppContext,
  type AppContextValue,
  type ProviderList,
} from "./AppContext";
import { alertClass, cardClass } from "./ui";

export function App() {
  const [providers, setProviders] = useState<ProviderList | null>(null);
  const [authLost, setAuthLost] = useState(false);

  const notifyError = useCallback((error: unknown) => {
    if (isApiError(error, "authentication_required")) {
      setAuthLost(true);
    }
  }, []);

  const reloadProviders = useCallback(
    () => api.providers().then(setProviders),
    [],
  );

  useEffect(() => {
    reloadProviders().catch(notifyError);
  }, [reloadProviders, notifyError]);

  const context = useMemo<AppContextValue>(
    () => ({ providers, reloadProviders, notifyError }),
    [providers, reloadProviders, notifyError],
  );

  return (
    <AppContext value={context}>
      <div className="mx-auto flex max-w-5xl flex-col gap-8 p-8">
        <header>
          <h1 className="text-2xl font-semibold">Orquestador Desktop</h1>
        </header>
        <main className="flex flex-col gap-8">
          {authLost && (
            <p role="alert" className={`${cardClass} ${alertClass}`}>
              La sesión ha caducado. Abre de nuevo el enlace de arranque.
            </p>
          )}
          <ProvidersPanel />
        </main>
      </div>
    </AppContext>
  );
}
