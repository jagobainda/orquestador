import { useEffect, type Dispatch } from "react";

import { api, isApiError } from "../api/client";
import { connectRunSocket } from "../api/runSocket";
import type { EventPage, Frame } from "../api/types";
import {
  isRunLive,
  projectRun,
  unresolvedInteractionIds,
  type AppAction,
  type RunProjection,
} from "./runState";

const EVENT_PAGE_SIZE = 500;

async function loadFrames(runId: string): Promise<Frame[]> {
  const frames: Frame[] = [];
  let page: EventPage | undefined;
  do {
    page = await api.events(runId, page?.next ?? 0, EVENT_PAGE_SIZE);
    frames.push(...page.events);
  } while (page.hasMore);
  return frames;
}

async function resyncRun(
  runId: string,
  dispatch: Dispatch<AppAction>,
  notifyError: (error: unknown) => void,
): Promise<number | null> {
  try {
    const snapshot = await api.run(runId);
    const projection = projectRun(snapshot, await loadFrames(runId));
    dispatch({ type: "run.loaded", projection });
    return isRunLive(projection.run.state) ? projection.lastSeq : null;
  } catch (error) {
    if (!isApiError(error)) {
      throw error;
    }
    notifyError(error);
    return null;
  }
}

export function useRunSync(
  runId: string | null,
  activeRun: RunProjection | null,
  dispatch: Dispatch<AppAction>,
  notifyError: (error: unknown) => void,
): void {
  useEffect(() => {
    if (runId === null) {
      return;
    }
    const socket = connectRunSocket({
      runId,
      resync: () => resyncRun(runId, dispatch, notifyError),
      onFrame: (frame) => {
        dispatch({ type: "run.frames", runId, frames: [frame] });
        if (frame.type === "run.updated" && !isRunLive(frame.data.state)) {
          socket.close();
        }
      },
      onStatus: (status) => dispatch({ type: "connection.changed", status }),
    });
    return () => socket.close();
  }, [runId, dispatch, notifyError]);

  const unresolved = unresolvedInteractionIds(activeRun).join(" ");
  useEffect(() => {
    if (runId === null || unresolved === "") {
      return;
    }
    api
      .run(runId)
      .then((snapshot) =>
        dispatch({
          type: "interactions.resolved",
          runId,
          interactions: snapshot.interactions,
        }),
      )
      .catch(notifyError);
  }, [runId, unresolved, dispatch, notifyError]);
}
