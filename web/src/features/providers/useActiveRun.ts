import { useCallback, useEffect, useState } from "react";

import { api } from "../../api/client";
import type { ActiveRun } from "../../api/types";
import { useApp } from "../../app/AppContext";

export function useActiveRun() {
  const { state, notifyError } = useApp();
  const [activeRun, setActiveRun] = useState<ActiveRun | null>(null);
  const runState = state.activeRun?.run.state;

  const refresh = useCallback(() => {
    api
      .activeRun()
      .then((response) => setActiveRun(response.activeRun))
      .catch(notifyError);
  }, [notifyError]);

  useEffect(refresh, [refresh, state.activeRunId, runState]);

  return { activeRun, refresh };
}
