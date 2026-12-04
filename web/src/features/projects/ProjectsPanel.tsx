import { useEffect, useId, useState, type FormEvent } from "react";

import { api } from "../../api/client";
import type { Project } from "../../api/types";
import { useApp } from "../../app/AppContext";
import { alertClass, buttonClass, fieldClass, useFailure } from "../chat/ui";
import {
  livePending,
  pendingLabel,
  RUN_STATE_LABELS,
  withRecent,
} from "./projects";

export function ProjectsPanel() {
  const { selectProject, notifyError } = useApp();
  const pathId = useId();
  const errorId = useId();
  const [projects, setProjects] = useState<Project[]>([]);
  const [canPick, setCanPick] = useState(false);
  const [path, setPath] = useState("");
  const [opening, setOpening] = useState(false);
  const { message, setMessage, fail } = useFailure();

  useEffect(() => {
    api
      .projects()
      .then((response) => setProjects(response.projects))
      .catch(notifyError);
    api
      .capabilities()
      .then((response) => setCanPick(response.nativeFolderPicker))
      .catch(notifyError);
  }, [notifyError]);

  const open = (request: () => Promise<{ project: Project | null }>) => {
    setOpening(true);
    setMessage(null);
    request()
      .then(({ project }) => {
        if (project !== null) {
          selectProject(project);
          setProjects((current) => withRecent(current, project));
          setPath("");
        }
      })
      .catch(fail)
      .finally(() => setOpening(false));
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    open(() => api.openProject(path.trim()));
  };

  return (
    <section aria-labelledby="projects-title">
      <h2 id="projects-title" className="text-lg font-semibold">
        Proyecto
      </h2>
      <form onSubmit={submit} className="mt-4 flex flex-col gap-3">
        <label htmlFor={pathId} className="font-semibold">
          Carpeta del proyecto
        </label>
        <div className="flex flex-wrap gap-4">
          <input
            id={pathId}
            type="text"
            spellCheck={false}
            autoComplete="off"
            placeholder="C:\ruta\al\proyecto"
            className={`font-mono ${fieldClass}`}
            value={path}
            aria-invalid={message !== null}
            aria-describedby={message === null ? undefined : errorId}
            onChange={(event) => setPath(event.target.value)}
          />
          <button
            type="submit"
            className={buttonClass}
            disabled={opening || path.trim() === ""}
          >
            Abrir
          </button>
          {canPick && (
            <button
              type="button"
              className={buttonClass}
              disabled={opening}
              onClick={() => open(api.pickProject)}
            >
              Elegir carpeta…
            </button>
          )}
        </div>
        {message !== null && (
          <p id={errorId} role="alert" className={alertClass}>
            {message}
          </p>
        )}
      </form>
      {projects.length > 0 && (
        <RecentProjects
          projects={projects}
          opening={opening}
          openProject={(path) => open(() => api.openProject(path))}
        />
      )}
    </section>
  );
}

export function RecentProjects({
  projects,
  opening,
  openProject,
}: {
  projects: Project[];
  opening: boolean;
  openProject(path: string): void;
}) {
  const { state } = useApp();

  return (
    <>
      <h3 className="mt-6 font-semibold">Recientes</h3>
      <ul className="mt-3 flex flex-col gap-3">
        {projects.map((project) => {
          const current = project.id === state.activeProject?.id;
          const entry = state.runs[project.id];
          const pending = livePending(entry);
          const activity =
            entry?.projection?.run.state === "paused" ? "paused" : "running";
          return (
            <li key={project.id}>
              <button
                type="button"
                aria-current={current ? "true" : undefined}
                className={`flex w-full flex-wrap items-center justify-between gap-2 text-left ${buttonClass}`}
                disabled={opening}
                onClick={() => openProject(project.path)}
              >
                <span className="font-mono break-all">{project.path}</span>
                <span className="flex flex-wrap gap-2 text-sm font-semibold text-accent-strong">
                  {current && <span>Abierto</span>}
                  {pending !== null && (
                    <span>{RUN_STATE_LABELS[activity]}</span>
                  )}
                  {pending !== null && pending > 0 && (
                    <span>{pendingLabel(pending)}</span>
                  )}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </>
  );
}
