import type {
  Event,
  Run,
  Worker,
  WorkerRole,
  WorkerState,
} from "../../api/types";
import { isRunLive } from "../../app/runState";

export type AgentState = Extract<Event, { kind: "status" }>["content"]["state"];

export type Outcome = Extract<Event, { kind: "result" }>["content"]["outcome"];

export const STATE_LABELS: Record<AgentState, string> = {
  starting: "Iniciando",
  running: "En curso",
  idle: "Inactivo",
  awaiting_input: "Esperando respuesta",
  completed: "Completado",
  failed: "Fallido",
  timed_out: "Tiempo agotado",
  canceled: "Cancelado",
  interrupted: "Interrumpido",
  unknown: "Desconocido",
};

const ROLE_LABELS: Record<WorkerRole, string> = {
  orchestrator: "Orquestador",
  exploration: "Exploración",
  implementation: "Implementación",
  integration: "Integración",
  review: "Revisión",
};

const LIVE_WORKER_STATES: ReadonlySet<WorkerState> = new Set([
  "starting",
  "running",
]);

export interface TreeNode {
  id: string;
  kind?: string;
  children: TreeNode[];
}

export interface TreeRow {
  id: string;
  level: number;
  posInSet: number;
  setSize: number;
  parentId: string | null;
  folded: boolean | null;
}

export interface TreeAction {
  type: "select" | "toggle";
  id: string;
}

export function outcomeLabel(outcome: Outcome): string {
  return outcome === "succeeded"
    ? STATE_LABELS.completed
    : STATE_LABELS[outcome];
}

export function roleLabel(role: WorkerRole | null): string {
  return role === null ? "Sin rol" : ROLE_LABELS[role];
}

export function isWorkerLive(state: WorkerState): boolean {
  return LIVE_WORKER_STATES.has(state);
}

export function modelLine(worker: Worker): string {
  return [worker.provider, worker.model, worker.effort]
    .filter((part): part is string => part !== null)
    .join(" · ");
}

const twoDigits = (value: number) => String(value).padStart(2, "0");

export function formatDuration(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  if (seconds < 60) {
    return `${seconds} s`;
  }
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) {
    return `${minutes} min ${twoDigits(seconds % 60)} s`;
  }
  return `${Math.floor(minutes / 60)} h ${twoDigits(minutes % 60)} min`;
}

export function formatClock(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  const hours = Math.floor(seconds / 3600);
  const clock = `${twoDigits(Math.floor(seconds / 60) % 60)}:${twoDigits(seconds % 60)}`;
  return hours > 0 ? `${hours}:${clock}` : clock;
}

export function runDuration(run: Run, now: number): number | null {
  const end =
    run.endedAt !== null
      ? Date.parse(run.endedAt)
      : isRunLive(run.state)
        ? now
        : null;
  return end === null ? null : Math.max(0, end - Date.parse(run.startedAt));
}

export function workerDuration(worker: Worker, now: number): number | null {
  if (worker.durationMs !== null) {
    return worker.durationMs;
  }
  if (worker.startedAt === null || !isWorkerLive(worker.state)) {
    return null;
  }
  return Math.max(0, now - Date.parse(worker.startedAt));
}

export function compareStart(a: Worker, b: Worker): number {
  if (a.startedAt === b.startedAt) {
    return 0;
  }
  if (a.startedAt === null) {
    return 1;
  }
  if (b.startedAt === null) {
    return -1;
  }
  return Date.parse(a.startedAt) - Date.parse(b.startedAt);
}

export function visibleRows<
  T extends { id: string; kind?: string; children: T[] },
>(
  roots: T[],
  folded: ReadonlySet<string>,
  isShown: (node: T) => boolean = () => true,
): TreeRow[] {
  const rows: TreeRow[] = [];
  const visit = (nodes: T[], level: number, parentId: string | null) => {
    nodes.forEach((node) => {
      const group = nodes.filter((sibling) => sibling.kind === node.kind);
      const nodeFolded = node.kind === "console" ? null : folded.has(node.id);
      rows.push({
        id: node.id,
        level,
        posInSet: group.indexOf(node) + 1,
        setSize: group.length,
        parentId,
        folded: nodeFolded,
      });
      const children = node.children.filter(
        (child) => isShown(child) && !(nodeFolded && child.kind === "console"),
      );
      visit(children, level + 1, node.id);
    });
  };
  visit(roots, 1, null);
  return rows;
}

export function focusTarget(
  rows: TreeRow[],
  allRows: TreeRow[],
  id: string,
): string {
  if (rows.some((row) => row.id === id)) {
    return id;
  }
  const parentId = allRows.find((row) => row.id === id)?.parentId ?? null;
  return parentId === null
    ? (rows[0]?.id ?? id)
    : focusTarget(rows, allRows, parentId);
}

export function treeKeyAction(
  rows: TreeRow[],
  selectedId: string,
  key: string,
): TreeAction | null {
  const index = rows.findIndex((row) => row.id === selectedId);
  const row = rows[index];
  const next = rows[index + 1];
  const select = (target: TreeRow | undefined): TreeAction | null =>
    target === undefined ? null : { type: "select", id: target.id };
  const toggle: TreeAction = { type: "toggle", id: selectedId };
  switch (key) {
    case "ArrowDown":
      return select(next);
    case "ArrowUp":
      return select(rows[index - 1]);
    case "Home":
      return select(rows[0]);
    case "End":
      return select(rows[rows.length - 1]);
    case "ArrowRight":
      if (row?.folded) {
        return toggle;
      }
      return next?.parentId === selectedId ? select(next) : null;
    case "ArrowLeft":
      if (row?.folded === false) {
        return toggle;
      }
      return select(rows.find((parent) => parent.id === row?.parentId));
    default:
      return null;
  }
}
