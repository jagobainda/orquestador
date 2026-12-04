import { useState } from "react";

import type { Interaction } from "../../api/types";
import {
  isInteractionRef,
  type PendingInteraction,
  type RunProjection,
} from "../../app/runState";
import { Composer } from "./Composer";
import {
  acceptsInput,
  interactionCards,
  orchestratorMessages,
  rememberInteractions,
  type OrchestratorMessage,
} from "./conversation";
import { InteractionCard } from "./InteractionCard";
import { Markdown } from "./Markdown";
import { logClass, rowClass } from "./ui";

const SPEAKER_LABELS: Record<
  OrchestratorMessage["content"]["speaker"],
  string
> = {
  user: "Tú",
  assistant: "Orquestador",
  system: "Sistema",
};

export function ChatPanel({ projection }: { projection: RunProjection }) {
  const { run, transcript, interactions, closedInteractions } = projection;
  const messages = orchestratorMessages(transcript);
  const enabled = acceptsInput(run.state);

  return (
    <div className="flex flex-col gap-6">
      <div
        role="log"
        aria-label="Mensajes de la conversación"
        tabIndex={0}
        className={`max-h-[50vh] min-h-32 ${logClass}`}
      >
        {messages.length === 0 ? (
          <p className="text-muted">Aún no hay mensajes.</p>
        ) : (
          <ol className="flex flex-col gap-5">
            {messages.map((message) => (
              <li
                key={message.id}
                aria-busy={message.content.provisional}
                className={
                  message.content.speaker === "user"
                    ? `px-5 py-3 ${rowClass}`
                    : "px-1"
                }
              >
                <p className="text-sm font-semibold text-muted">
                  {SPEAKER_LABELS[message.content.speaker]}
                  {message.content.provisional && " · escribiendo…"}
                </p>
                <Markdown text={message.content.text} />
              </li>
            ))}
          </ol>
        )}
      </div>
      <Interactions
        runId={run.id}
        pending={interactions}
        closed={closedInteractions}
        enabled={enabled}
      />
      <Composer
        runId={run.id}
        enabled={enabled}
        disabledHint={
          run.state === "paused"
            ? "Reanuda el orquestador para escribir."
            : undefined
        }
      />
    </div>
  );
}

function Interactions({
  runId,
  pending,
  closed,
  enabled,
}: {
  runId: string;
  pending: PendingInteraction[];
  closed: RunProjection["closedInteractions"];
  enabled: boolean;
}) {
  const [seen, setSeen] = useState<Interaction[]>([]);
  const [answered, setAnswered] = useState<ReadonlySet<string>>(new Set());
  const remembered = rememberInteractions(seen, pending);
  if (remembered !== seen) {
    setSeen(remembered);
  }
  const cards = interactionCards(remembered, closed, answered);
  const loading = pending.some(isInteractionRef);

  if (cards.length === 0 && !loading) {
    return null;
  }
  return (
    <section aria-label="Preguntas y permisos" className="flex flex-col gap-5">
      {loading && (
        <p role="status" className="text-muted">
          Cargando solicitud pendiente…
        </p>
      )}
      {cards.map((card) => (
        <InteractionCard
          key={card.interaction.id}
          runId={runId}
          card={card}
          enabled={enabled}
          onAnswered={(id) =>
            setAnswered((current) => new Set(current).add(id))
          }
        />
      ))}
    </section>
  );
}
