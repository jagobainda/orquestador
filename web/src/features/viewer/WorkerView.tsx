import { useLayoutEffect, useRef, type ReactNode } from "react";

import type { Event, Worker } from "../../api/types";
import { Markdown } from "../chat/Markdown";
import { focusRing } from "../chat/ui";
import {
  agentTranscript,
  isNearBottom,
  summaryLine,
  type ToolItem,
  type TranscriptItem,
} from "./transcript";
import {
  formatDuration,
  modelLine,
  outcomeLabel,
  roleLabel,
  STATE_LABELS,
  workerDuration,
} from "./workers";

type Speaker = Extract<Event, { kind: "message" }>["content"]["speaker"];

const SPEAKER_LABELS: Record<Speaker, string> = {
  user: "Entrada",
  assistant: "Agente",
  system: "Sistema",
};

const stateClass = "font-medium text-accent-strong";

const blockClass =
  "mt-1 font-mono text-sm break-words whitespace-pre-wrap text-ink";

function useFollowBottom(content: unknown) {
  const ref = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  useLayoutEffect(() => {
    const element = ref.current;
    if (element !== null && following.current) {
      element.scrollTop = element.scrollHeight;
    }
  }, [content]);
  const onScroll = () => {
    if (ref.current !== null) {
      following.current = isNearBottom(ref.current);
    }
  };
  return { ref, onScroll };
}

interface WorkerViewProps {
  worker: Worker;
  transcript: Event[];
  now: number;
}

export function WorkerView({ worker, transcript, now }: WorkerViewProps) {
  const items = agentTranscript(transcript, worker.id);
  const { ref, onScroll } = useFollowBottom(transcript);
  const duration = workerDuration(worker, now);
  const title = roleLabel(worker.role);

  return (
    <div className="flex min-w-0 flex-col gap-4">
      <h3 className="font-semibold">
        {title}{" "}
        <span className="font-mono text-sm font-normal break-all text-muted">
          {worker.id}
        </span>
      </h3>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        <Fact label="Estado">
          <span className={stateClass}>{STATE_LABELS[worker.state]}</span>
        </Fact>
        <Fact label="Proveedor">{modelLine(worker)}</Fact>
        {worker.phase !== null && <Fact label="Fase">{worker.phase}</Fact>}
        {duration !== null && (
          <Fact label="Duración">{formatDuration(duration)}</Fact>
        )}
        {worker.exitCode !== null && (
          <Fact label="Código de salida">{worker.exitCode}</Fact>
        )}
        {worker.selectionReason !== null && (
          <Fact label="Motivo de selección">{worker.selectionReason}</Fact>
        )}
        {worker.assignedFiles.length > 0 && (
          <Fact label="Archivos asignados">
            <ul>
              {worker.assignedFiles.map((file) => (
                <li key={file} className="font-mono text-sm break-all">
                  {file}
                </li>
              ))}
            </ul>
          </Fact>
        )}
      </dl>
      {worker.report !== null && (
        <details className="rounded-control px-4 py-3 shadow-control contrast-more:border contrast-more:border-muted">
          <summary className={`cursor-pointer font-semibold ${focusRing}`}>
            Informe
          </summary>
          <Markdown text={worker.report} />
        </details>
      )}
      <div
        ref={ref}
        role="log"
        aria-label={`Transcripción: ${title}`}
        tabIndex={0}
        onScroll={onScroll}
        className={`max-h-[60vh] overflow-y-auto rounded-card bg-surface p-6 inset-shadow-sunken ${focusRing}`}
      >
        {items.length === 0 ? (
          <p className="text-muted">Aún no hay actividad de este trabajador.</p>
        ) : (
          <ol className="flex flex-col gap-5">
            {items.map((item) => (
              <li key={item.id}>
                <TranscriptEntry item={item} />
              </li>
            ))}
          </ol>
        )}
      </div>
    </div>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt className="text-muted">{label}</dt>
      <dd className="min-w-0 break-words">{children}</dd>
    </>
  );
}

function TranscriptEntry({ item }: { item: TranscriptItem }) {
  switch (item.kind) {
    case "message": {
      const { speaker, text, provisional } = item.event.content;
      return (
        <div aria-busy={provisional}>
          <p className="text-sm font-semibold text-muted">
            {SPEAKER_LABELS[speaker]}
            {provisional && " · escribiendo…"}
          </p>
          <Markdown text={text} />
        </div>
      );
    }
    case "tool":
      return <ToolEntry item={item} />;
    case "result": {
      const { scope, outcome, summary, exitCode } = item.event.content;
      return (
        <div>
          <p>
            <span className="font-semibold">
              {scope === "turn" ? "Fin del turno" : "Fin del trabajo"}:{" "}
            </span>
            <span className={stateClass}>{outcomeLabel(outcome)}</span>
            {exitCode !== null && (
              <span className="text-muted"> · código {exitCode}</span>
            )}
          </p>
          {summary !== null && <Markdown text={summary} />}
        </div>
      );
    }
    case "status": {
      const { state, detail } = item.event.content;
      return (
        <p className="text-sm">
          <span className="text-muted">Estado: </span>
          <span className={stateClass}>{STATE_LABELS[state]}</span>
          {detail !== null && ` · ${detail}`}
        </p>
      );
    }
  }
}

function toolStatus({ result }: ToolItem): string {
  if (result === null) {
    return "Sin resultado";
  }
  return result.content.isError ? "Error" : "Correcto";
}

function ToolEntry({ item }: { item: ToolItem }) {
  const { call, result } = item;
  return (
    <details className="rounded-control px-4 py-3 shadow-control contrast-more:border contrast-more:border-muted">
      <summary className={`cursor-pointer ${focusRing}`}>
        <span className="font-semibold">
          {call?.content.name ?? "Herramienta"}
        </span>
        {call !== null && (
          <span className="font-mono text-sm break-all text-muted">
            {" "}
            {summaryLine(call.content.inputSummary)}
          </span>
        )}
        <span className={`text-sm ${stateClass}`}> · {toolStatus(item)}</span>
      </summary>
      {call !== null && (
        <>
          <p className="mt-3 text-sm font-semibold text-muted">Entrada</p>
          <pre className={blockClass}>{call.content.inputSummary}</pre>
        </>
      )}
      {result !== null && (
        <>
          <p className="mt-3 text-sm font-semibold text-muted">
            {result.content.isError ? "Error" : "Resultado"}
          </p>
          <pre className={blockClass}>{result.content.output}</pre>
        </>
      )}
    </details>
  );
}
