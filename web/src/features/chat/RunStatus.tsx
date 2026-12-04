import { useState } from "react";

import { api } from "../../api/client";
import type { Run } from "../../api/types";
import { isRunLive } from "../../app/runState";
import { pendingLabel, RUN_STATE_LABELS } from "../projects/projects";
import { alertClass, buttonClass, noticeClass, useFailure } from "./ui";

interface StatusProps {
  run: Run;
  pending: number;
}

export function RunStatus({ run, pending }: StatusProps) {
  const [confirming, setConfirming] = useState(false);
  const [updating, setUpdating] = useState(false);
  const { message, setMessage, fail } = useFailure();
  const canPause =
    run.state === "running" ||
    run.state === "idle" ||
    run.state === "awaiting_input";
  const paused = run.state === "paused";
  const live = isRunLive(run.state);

  const update = (request: (runId: string) => Promise<unknown>) => {
    setConfirming(false);
    setUpdating(true);
    setMessage(null);
    request(run.id)
      .catch(fail)
      .finally(() => setUpdating(false));
  };

  return (
    <div className={noticeClass}>
      <p role="status">
        <span className="font-semibold">Ejecución: </span>
        <span className="font-semibold text-accent-strong">
          {RUN_STATE_LABELS[run.state]}
        </span>
        {pending > 0 && ` · ${pendingLabel(pending)}`}
      </p>
      {run.state === "interrupted" && run.resumeCommand !== null && (
        <div className="flex flex-col gap-2">
          <p>Para reanudarla, ejecuta en una terminal:</p>
          <code className="font-mono break-all select-all">
            {run.resumeCommand}
          </code>
        </div>
      )}
      {live && (
        <div className="flex flex-wrap gap-4">
          {(canPause || paused) && (
            <button
              type="button"
              className={buttonClass}
              disabled={updating}
              onClick={() => update(paused ? api.resumeRun : api.pauseRun)}
            >
              {paused ? "Reanudar orquestador" : "Pausar orquestador"}
            </button>
          )}
          {confirming ? (
            <div
              role="group"
              aria-label="Confirmar detención"
              className="flex basis-full flex-col gap-3"
            >
              <p>¿Detener el orquestador? Se terminará su árbol de procesos.</p>
              <div className="flex flex-wrap gap-4">
                <button
                  type="button"
                  className={buttonClass}
                  onClick={() => update(api.stopRun)}
                >
                  Sí, detener
                </button>
                <button
                  type="button"
                  autoFocus
                  className={buttonClass}
                  onClick={() => setConfirming(false)}
                >
                  Cancelar
                </button>
              </div>
            </div>
          ) : (
            <button
              type="button"
              className={buttonClass}
              disabled={updating}
              onClick={() => setConfirming(true)}
            >
              Detener orquestador
            </button>
          )}
        </div>
      )}
      {message !== null && (
        <p role="alert" className={alertClass}>
          {message}
        </p>
      )}
    </div>
  );
}
