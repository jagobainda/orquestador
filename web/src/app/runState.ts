import { sequenceStep, type SocketStatus } from "../api/runSocket";
import type {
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

export interface AppState {
  activeProject: Project | null;
  activeRunId: string | null;
  activeRun: RunProjection | null;
  connection: SocketStatus;
  authLost: boolean;
}

export type AppAction =
  | { type: "project.selected"; project: Project | null }
  | { type: "run.opened"; runId: string | null }
  | { type: "run.loaded"; projection: RunProjection }
  | { type: "run.frames"; runId: string; frames: Frame[] }
  | {
      type: "interactions.resolved";
      runId: string;
      interactions: Interaction[];
    }
  | { type: "connection.changed"; status: SocketStatus }
  | { type: "auth.lost" };

export const initialAppState: AppState = {
  activeProject: null,
  activeRunId: null,
  activeRun: null,
  connection: "closed",
  authLost: false,
};

const LIVE_RUN_STATES: ReadonlySet<RunState> = new Set([
  "starting",
  "running",
  "idle",
  "awaiting_input",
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

function updateActiveRun(
  state: AppState,
  runId: string,
  update: (projection: RunProjection) => RunProjection,
): AppState {
  return state.activeRun !== null && state.activeRunId === runId
    ? { ...state, activeRun: update(state.activeRun) }
    : state;
}

export function appReducer(state: AppState, action: AppAction): AppState {
  switch (action.type) {
    case "project.selected":
      return action.project?.id === state.activeProject?.id
        ? { ...state, activeProject: action.project }
        : {
            ...state,
            activeProject: action.project,
            activeRunId: null,
            activeRun: null,
          };
    case "run.opened":
      return action.runId === state.activeRunId
        ? state
        : { ...state, activeRunId: action.runId, activeRun: null };
    case "run.loaded":
      return action.projection.run.id === state.activeRunId
        ? { ...state, activeRun: action.projection }
        : state;
    case "run.frames":
      return updateActiveRun(state, action.runId, (projection) =>
        applyFrames(projection, action.frames),
      );
    case "interactions.resolved":
      return updateActiveRun(state, action.runId, (projection) =>
        resolveInteractions(projection, action.interactions),
      );
    case "connection.changed":
      return { ...state, connection: action.status };
    case "auth.lost":
      return { ...state, authLost: true };
  }
}
