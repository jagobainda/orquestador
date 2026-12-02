import type { Event, Interaction, RunState } from "../../api/types";
import {
  isInteractionRef,
  isRunLive,
  type PendingInteraction,
} from "../../app/runState";

export type OrchestratorMessage = Extract<Event, { kind: "message" }>;

export type CardStatus = "open" | "answered" | "withdrawn" | "expired";

export interface InteractionCardModel {
  interaction: Interaction;
  status: CardStatus;
}

export const ORCHESTRATOR_AGENT_ID = "root";

export function acceptsInput(state: RunState): boolean {
  return isRunLive(state) && state !== "stopping";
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

function closedStatus(runState: RunState): CardStatus {
  return acceptsInput(runState) ? "withdrawn" : "expired";
}

export function interactionCards(
  seen: Interaction[],
  pending: PendingInteraction[],
  answered: ReadonlySet<string>,
  runState: RunState,
): InteractionCardModel[] {
  const open = new Set(pending.map((interaction) => interaction.id));
  return seen.map((interaction) => ({
    interaction,
    status: answered.has(interaction.id)
      ? "answered"
      : open.has(interaction.id)
        ? "open"
        : closedStatus(runState),
  }));
}
