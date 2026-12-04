import type { Project, RunState } from "../../api/types";
import { isRunLive, type RunEntry } from "../../app/runState";

export const RUN_STATE_LABELS: Record<RunState, string> = {
  starting: "Iniciando",
  running: "En curso",
  idle: "Esperando tu mensaje",
  awaiting_input: "Esperando tu respuesta",
  paused: "En pausa",
  stopping: "Deteniendo",
  completed: "Completada",
  failed: "Fallida",
  canceled: "Cancelada",
  interrupted: "Interrumpida",
};

export function withRecent(projects: Project[], project: Project): Project[] {
  return [project, ...projects.filter((known) => known.id !== project.id)];
}

export function pendingLabel(count: number): string {
  return count === 1 ? "1 pendiente" : `${count} pendientes`;
}

export function livePending(entry: RunEntry | undefined): number | null {
  const projection = entry?.projection;
  return projection && isRunLive(projection.run.state)
    ? projection.interactions.length
    : null;
}
