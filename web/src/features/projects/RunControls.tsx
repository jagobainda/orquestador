import { useCallback, useEffect, useId, useState, type FormEvent } from "react";

import { api } from "../../api/client";
import type { ActiveRun, Project, Run } from "../../api/types";
import { useApp } from "../../app/AppContext";
import { isRunLive } from "../../app/runState";
import { acceptsInput } from "../chat/conversation";
import { alertClass, buttonClass, fieldClass, useFailure } from "../chat/ui";
import { pendingLabel, RUN_STATE_LABELS } from "./projects";

const noticeClass =
  "flex flex-col gap-3 rounded-control p-4 inset-shadow-control";

export function RunControls({ project }: { project: Project }) {
  const { state, selectProject, openRun } = useApp();
  const promptId = useId();
  const [prompt, setPrompt] = useState("");
  const [starting, setStarting] = useState(false);
  const [activeRun, setActiveRun] = useState<ActiveRun | null>(null);
  const { message, setMessage, fail } = useFailure();
  const run = state.activeRun?.run ?? null;
  const loading = state.activeRunId !== null && run === null;
  const live = run !== null && isRunLive(run.state);
  const elsewhere =
    activeRun !== null && activeRun.runId !== state.activeRunId
      ? activeRun
      : null;

  const refreshActiveRun = useCallback(
    () =>
      api
        .activeRun()
        .then((response) => setActiveRun(response.activeRun))
        .catch(fail),
    [fail],
  );

  useEffect(() => {
    refreshActiveRun();
  }, [refreshActiveRun, run?.state]);

  const openActiveRun = (active: ActiveRun) =>
    api
      .projects()
      .then(({ projects }) => {
        selectProject(
          projects.find((known) => known.id === active.projectId) ?? null,
        );
        openRun(active.runId);
      })
      .catch(fail);

  const start = (event: FormEvent) => {
    event.preventDefault();
    setStarting(true);
    setMessage(null);
    api
      .startRun(project.id, prompt)
      .then((response) => {
        setPrompt("");
        openRun(response.run.id);
      })
      .catch((error: unknown) => {
        fail(error);
        refreshActiveRun();
      })
      .finally(() => setStarting(false));
  };

  return (
    <div className="mt-6 flex flex-col gap-4">
      {elsewhere !== null && (
        <div className={noticeClass}>
          <p role="status" className={alertClass}>
            Ya hay una ejecución activa ({RUN_STATE_LABELS[elsewhere.state]},{" "}
            {pendingLabel(elsewhere.pendingInteractions)}). Solo puede haber una
            a la vez.
          </p>
          <div>
            <button
              type="button"
              className={buttonClass}
              onClick={() => openActiveRun(elsewhere)}
            >
              Abrir la ejecución activa
            </button>
          </div>
        </div>
      )}
      {loading && (
        <p role="status" className="text-muted">
          Cargando ejecución…
        </p>
      )}
      {run !== null && (
        <RunStatus
          run={run}
          pending={state.activeRun?.interactions.length ?? 0}
          onStop={() => api.stopRun(run.id).catch(fail)}
        />
      )}
      {!live && !loading && (
        <form onSubmit={start} className="flex flex-col gap-3">
          <h3 className="font-semibold">Nueva ejecución</h3>
          <label htmlFor={promptId}>Prompt para el orquestador</label>
          <textarea
            id={promptId}
            rows={6}
            placeholder="Pega aquí la tarea…"
            className={fieldClass}
            value={prompt}
            onChange={(event) => setPrompt(event.target.value)}
          />
          <div>
            <button
              type="submit"
              className={buttonClass}
              disabled={starting || prompt.trim() === ""}
            >
              Iniciar orquestador
            </button>
          </div>
        </form>
      )}
      {message !== null && (
        <p role="alert" className={alertClass}>
          {message}
        </p>
      )}
    </div>
  );
}

interface StatusProps {
  run: Run;
  pending: number;
  onStop(): void;
}

function RunStatus({ run, pending, onStop }: StatusProps) {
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
