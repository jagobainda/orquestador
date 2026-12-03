import { useId, useState, type FormEvent } from "react";

import { api, isApiError } from "../../api/client";
import type { OrchestratorModels } from "../../api/types";
import { useApp } from "../../app/AppContext";
import {
  alertClass,
  buttonClass,
  cardClass,
  fieldClass,
  submitOnShortcut,
  useFailure,
} from "./ui";

export interface ModelChoice {
  list: OrchestratorModels | null;
  error: string | null;
}

interface StartPanelProps {
  projectId: string | null;
  models: ModelChoice;
  reloadModels(): void;
}

function startBlocker(
  projectId: string | null,
  models: ModelChoice,
  model: string | null,
): string | null {
  if (projectId === null) {
    return "Elige un proyecto en la barra lateral.";
  }
  if (models.list !== null && model === null) {
    return "No hay modelos de Claude habilitados.";
  }
  return null;
}

export function StartPanel({
  projectId,
  models,
  reloadModels,
}: StartPanelProps) {
  const { openRun, refreshActiveRuns } = useApp();
  const titleId = useId();
  const [prompt, setPrompt] = useState("");
  const [chosen, setChosen] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  const { message, setMessage, fail } = useFailure();
  const available = models.list?.models ?? [];
  const model = available.some((option) => option.id === chosen)
    ? chosen
    : (models.list?.defaultModel ?? null);
  const blocker = startBlocker(projectId, models, model);
  const ready =
    !starting && projectId !== null && model !== null && prompt.trim() !== "";

  const start = (event: FormEvent) => {
    event.preventDefault();
    if (!ready) {
      return;
    }
    setStarting(true);
    setMessage(null);
    api
      .startRun({ projectId, prompt, model })
      .then((response) => {
        setPrompt("");
        openRun(projectId, response.run.id);
      })
      .catch((error: unknown) => {
        fail(error);
        if (isApiError(error, "project_busy")) {
          refreshActiveRuns();
        }
        if (isApiError(error, "invalid_model")) {
          reloadModels();
        }
      })
      .finally(() => setStarting(false));
  };

  return (
    <section
      aria-labelledby={titleId}
      className={`flex min-h-0 flex-1 flex-col gap-4 ${cardClass}`}
    >
      <h2 id={titleId} className="text-lg font-semibold">
        /orquestador
      </h2>
      <form onSubmit={start} className="flex min-h-0 flex-1 flex-col gap-4">
        <textarea
          aria-label="Prompt del orquestador"
          placeholder="Pega aquí la tarea…"
          className={`min-h-16 flex-1 resize-none ${fieldClass}`}
          value={prompt}
          onChange={(event) => setPrompt(event.target.value)}
          onKeyDown={submitOnShortcut}
        />
        <div className="flex flex-wrap items-center justify-between gap-4">
          <select
            aria-label="Modelo del orquestador"
            className={`max-w-xs ${fieldClass}`}
            value={model ?? ""}
            disabled={available.length === 0}
            onChange={(event) => setChosen(event.target.value)}
          >
            {available.map((option) => (
              <option key={option.id} value={option.id}>
                {option.name}
              </option>
            ))}
          </select>
          <button type="submit" className={buttonClass} disabled={!ready}>
            Iniciar orquestador
          </button>
        </div>
        {blocker !== null && <p className="text-muted">{blocker}</p>}
        {models.error !== null && (
          <p role="alert" className={alertClass}>
            {models.error}
          </p>
        )}
        {message !== null && (
          <p role="alert" className={alertClass}>
            {message}
          </p>
        )}
      </form>
    </section>
  );
}
