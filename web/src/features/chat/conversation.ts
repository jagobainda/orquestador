import type { Event, Interaction, RunState } from "../../api/types";
import {
  isInteractionRef,
  isRunLive,
  type InteractionOutcome,
  type PendingInteraction,
  type RunProjection,
} from "../../app/runState";

export type OrchestratorMessage = Extract<Event, { kind: "message" }>;

export type CardStatus = "open" | InteractionOutcome;

export interface InteractionCardModel {
  interaction: Interaction;
  status: CardStatus;
}

export const ORCHESTRATOR_AGENT_ID = "root";

export function acceptsInput(state: RunState): boolean {
  return isRunLive(state) && state !== "paused" && state !== "stopping";
}

export function orchestratorMessages(
  transcript: Event[],
): OrchestratorMessage[] {
  return transcript.filter(
    (event): event is OrchestratorMessage =>
      event.agentId === ORCHESTRATOR_AGENT_ID && event.kind === "message",
  );
}

export function rememberInteractions(
  seen: Interaction[],
  pending: PendingInteraction[],
): Interaction[] {
  const fresh = pending.filter(
    (interaction): interaction is Interaction =>
      !seen.some((known) => known.id === interaction.id) &&
      !isInteractionRef(interaction),
  );
  return fresh.length === 0 ? seen : [...seen, ...fresh];
}

export function interactionCards(
  seen: Interaction[],
  closed: RunProjection["closedInteractions"],
  answered: ReadonlySet<string>,
): InteractionCardModel[] {
  return seen.map((interaction) => ({
    interaction,
    status:
      closed[interaction.id] ??
      (answered.has(interaction.id) ? "answered" : "open"),
  }));
}
