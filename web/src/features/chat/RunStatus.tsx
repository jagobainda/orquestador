import { useState } from "react";

import type { Run } from "../../api/types";
import { pendingLabel, RUN_STATE_LABELS } from "../projects/projects";
import { acceptsInput } from "./conversation";
import { buttonClass, noticeClass } from "./ui";

interface StatusProps {
  run: Run;
  pending: number;
  onStop(): void;
}

export function RunStatus({ run, pending, onStop }: StatusProps) {
  const [confirming, setConfirming] = useState(false);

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
      {acceptsInput(run.state) &&
        (confirming ? (
          <div
            role="group"
            aria-label="Confirmar detención"
            className="flex flex-col gap-3"
          >
            <p>¿Detener el orquestador? Se terminará su árbol de procesos.</p>
            <div className="flex flex-wrap gap-4">
              <button
                type="button"
                className={buttonClass}
                onClick={() => {
                  setConfirming(false);
                  onStop();
                }}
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
          <div>
            <button
              type="button"
              className={buttonClass}
              onClick={() => setConfirming(true)}
            >
              Detener orquestador
            </button>
          </div>
        ))}
    </div>
  );
}
