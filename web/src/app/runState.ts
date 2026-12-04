import { sequenceStep, type SocketStatus } from "../api/runSocket";
import type {
  ActiveRun,
  Event,
  Frame,
  Interaction,
  InteractionRef,
  Project,
  Run,
  RunSnapshot,
  RunState,
  Worker,
} from "../api/types";

export type PendingInteraction = Interaction | InteractionRef;

export type InteractionOutcome = Extract<
  Frame,
  { type: "interaction.closed" }
>["data"]["outcome"];

export interface RunProjection {
  run: Run;
  workers: Worker[];
  transcript: Event[];
  interactions: PendingInteraction[];
  closedInteractions: Partial<Record<string, InteractionOutcome>>;
  snapshotCursor: number;
  lastSeq: number;
}

export interface WorkerNode {
  worker: Worker;
  children: WorkerNode[];
}

export interface RunEntry {
  runId: string;
  projection: RunProjection | null;
  connection: SocketStatus;
}

export interface AppState {
  activeProject: Project | null;
  runs: Partial<Record<string, RunEntry>>;
  authLost: boolean;
}

export type AppAction =
  | { type: "project.selected"; project: Project | null }
  | { type: "run.opened"; projectId: string; runId: string }
  | { type: "run.closed"; projectId: string }
  | { type: "runs.restored"; activeRuns: ActiveRun[] }
  | { type: "run.loaded"; projection: RunProjection }
  | { type: "run.frames"; runId: string; frames: Frame[] }
  | {
      type: "interactions.resolved";
      runId: string;
      interactions: Interaction[];
    }
  | { type: "connection.changed"; runId: string; status: SocketStatus }
  | { type: "auth.lost" };

export const initialAppState: AppState = {
  activeProject: null,
  runs: {},
  authLost: false,
};

const LIVE_RUN_STATES: ReadonlySet<RunState> = new Set([
  "starting",
  "running",
  "idle",
  "awaiting_input",
  "paused",
  "stopping",
]);

export function isRunLive(state: RunState): boolean {
  return LIVE_RUN_STATES.has(state);
}

export function isInteractionRef(
  interaction: PendingInteraction,
): interaction is InteractionRef {
  return !("createdAt" in interaction);
}

function upsert<T extends { id: string }>(items: T[], item: T): void {
  const index = items.findIndex((existing) => existing.id === item.id);
  if (index === -1) {
    items.push(item);
  } else {
    items[index] = item;
  }
}

function applyStateFrame(projection: RunProjection, frame: Frame): void {
  switch (frame.type) {
    case "run.updated":
      projection.run = frame.data;
      break;
    case "worker.upserted":
      upsert(projection.workers, frame.data);
      break;
    case "interaction.opened": {
      const existing = projection.interactions.find(
        (interaction) => interaction.id === frame.data.id,
      );
      if (!existing || isInteractionRef(existing)) {
        upsert(projection.interactions, frame.data);
      }
      break;
    }
    case "interaction.closed":
      projection.interactions = projection.interactions.filter(
        (interaction) => interaction.id !== frame.data.id,
      );
      break;
  }
}

export function applyFrames(
  projection: RunProjection,
  frames: Frame[],
): RunProjection {
  const next: RunProjection = {
    ...projection,
    workers: [...projection.workers],
    transcript: [...projection.transcript],
    interactions: [...projection.interactions],
    closedInteractions: { ...projection.closedInteractions },
  };
  const transcriptIndex = new Map(
    next.transcript.map((event, index) => [event.id, index]),
  );
  for (const frame of frames) {
    if (sequenceStep(next.lastSeq, frame.seq) !== "next") {
      continue;
    }
    next.lastSeq = frame.seq;
    if (frame.type === "interaction.closed") {
      next.closedInteractions[frame.data.id] = frame.data.outcome;
    }
    if (frame.type === "transcript.upserted") {
      const index = transcriptIndex.get(frame.data.id);
      if (index === undefined) {
        transcriptIndex.set(frame.data.id, next.transcript.length);
        next.transcript.push(frame.data);
      } else {
        next.transcript[index] = frame.data;
      }
    } else if (frame.seq > next.snapshotCursor) {
      applyStateFrame(next, frame);
    }
  }
  return next;
}

export function projectRun(
  snapshot: RunSnapshot,
  frames: Frame[],
): RunProjection {
  return applyFrames(
    {
      run: snapshot.run,
      workers: snapshot.workers,
      transcript: [],
      interactions: snapshot.interactions,
      closedInteractions: {},
      snapshotCursor: snapshot.cursor,
      lastSeq: 0,
    },
    frames,
  );
}

export function workerTree(workers: Worker[]): WorkerNode[] {
  const nodes = new Map<string, WorkerNode>(
    workers.map((worker) => [worker.id, { worker, children: [] }]),
  );
  const roots: WorkerNode[] = [];
  for (const node of nodes.values()) {
    const parent =
      node.worker.parentId === null
        ? undefined
        : nodes.get(node.worker.parentId);
    (parent?.children ?? roots).push(node);
  }
  return roots;
}

export function unresolvedInteractionIds(
  projection: RunProjection | null,
): string[] {
  return (projection?.interactions ?? [])
    .filter(isInteractionRef)
    .map((interaction) => interaction.id);
}

function resolveInteractions(
  projection: RunProjection,
  interactions: Interaction[],
): RunProjection {
  return {
    ...projection,
    interactions: projection.interactions.map((pending) =>
      isInteractionRef(pending)
        ? (interactions.find((full) => full.id === pending.id) ?? pending)
        : pending,
    ),
  };
}

export function visibleRun(state: AppState): RunEntry | null {
  return state.activeProject === null
    ? null
    : (state.runs[state.activeProject.id] ?? null);
}

function openRun(state: AppState, projectId: string, runId: string): AppState {
  return state.runs[projectId]?.runId === runId
    ? state
    : {
        ...state,
        runs: {
          ...state.runs,
          [projectId]: { runId, projection: null, connection: "connecting" },
        },
      };
}

function updateRun(
  state: AppState,
  runId: string,
  update: (entry: RunEntry) => RunEntry,
): AppState {
  for (const [projectId, entry] of Object.entries(state.runs)) {
    if (entry?.runId === runId) {
      return { ...state, runs: { ...state.runs, [projectId]: update(entry) } };
    }
  }
  return state;
}

function updateProjection(
  state: AppState,
  runId: string,
  update: (projection: RunProjection) => RunProjection,
): AppState {
  return updateRun(state, runId, (entry) =>
    entry.projection === null
      ? entry
      : { ...entry, projection: update(entry.projection) },
  );
}

export function appReducer(state: AppState, action: AppAction): AppState {
  switch (action.type) {
    case "project.selected":
      return { ...state, activeProject: action.project };
    case "run.opened":
      return openRun(state, action.projectId, action.runId);
    case "run.closed": {
      const runs = { ...state.runs };
      delete runs[action.projectId];
      return { ...state, runs };
    }
    case "runs.restored":
      return action.activeRuns.reduce(
        (next, active) => openRun(next, active.projectId, active.runId),
        state,
      );
    case "run.loaded":
      return updateRun(state, action.projection.run.id, (entry) => ({
        ...entry,
        projection: action.projection,
      }));
    case "run.frames":
      return updateProjection(state, action.runId, (projection) =>
        applyFrames(projection, action.frames),
      );
    case "interactions.resolved":
      return updateProjection(state, action.runId, (projection) =>
        resolveInteractions(projection, action.interactions),
      );
    case "connection.changed":
      return updateRun(state, action.runId, (entry) => ({
        ...entry,
        connection: action.status,
      }));
    case "auth.lost":
      return { ...state, authLost: true };
  }
}
