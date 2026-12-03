import { useState } from "react";

import type { Interaction } from "../../api/types";
import { useApp } from "../../app/AppContext";
import {
  isInteractionRef,
  type PendingInteraction,
  type RunProjection,
} from "../../app/runState";
import { RunControls } from "../projects/RunControls";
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
import { cardClass, logClass, rowClass } from "./ui";

const SPEAKER_LABELS: Record<
  OrchestratorMessage["content"]["speaker"],
  string
> = {
  user: "Tú",
  assistant: "Orquestador",
  system: "Sistema",
};

export function ChatPanel() {
  const { state } = useApp();
  const projection = state.activeRun;

  return (
    <section
      aria-labelledby="chat-title"
      className={`flex flex-col gap-6 lg:min-h-0 lg:overflow-y-auto ${cardClass}`}
    >
      <h2 id="chat-title" className="text-lg font-semibold">
        Conversación con el orquestador
      </h2>
      {state.activeProject !== null && (
        <RunControls project={state.activeProject} />
      )}
      {projection === null ? (
        <p className="text-muted">
          Abre un proyecto e inicia una ejecución para conversar con el
          orquestador.
        </p>
      ) : (
        <Conversation key={projection.run.id} projection={projection} />
      )}
    </section>
  );
}

function Conversation({ projection }: { projection: RunProjection }) {
  const { run, transcript, interactions, closedInteractions } = projection;
  const messages = orchestratorMessages(transcript);

  return (
    <div className="flex flex-col gap-6 lg:flex-1">
      <div
        role="log"
        aria-label="Mensajes de la conversación"
        tabIndex={0}
        className={`max-h-[60vh] lg:max-h-none lg:min-h-48 lg:flex-1 ${logClass}`}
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
      />
      <Composer runId={run.id} enabled={acceptsInput(run.state)} />
    </div>
  );
}

function Interactions({
  runId,
  pending,
  closed,
}: {
  runId: string;
  pending: PendingInteraction[];
  closed: RunProjection["closedInteractions"];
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
          onAnswered={(id) =>
            setAnswered((current) => new Set(current).add(id))
          }
        />
      ))}
    </section>
  );
}
