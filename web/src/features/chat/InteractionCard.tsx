import { useId, useState, type FormEvent } from "react";

import { api } from "../../api/client";
import type {
  Answer,
  Interaction,
  Permission,
  Question,
  QuestionItem,
} from "../../api/types";
import {
  buildQuestionAnswer,
  chooseOption,
  chooseOther,
  draftFor,
  permissionAnswer,
  type QuestionDraft,
  type QuestionDrafts,
} from "./answers";
import type { CardStatus, InteractionCardModel } from "./conversation";
import {
  alertClass,
  buttonClass,
  choiceClass,
  fieldClass,
  focusRing,
  useFailure,
} from "./ui";

const KIND_LABELS: Record<Interaction["kind"], string> = {
  question: "Pregunta del orquestador",
  permission: "Solicitud de permiso",
};

const STATUS_LABELS: Record<CardStatus, string> = {
  open: "Pendiente de tu respuesta",
  answered: "Respondida",
  withdrawn: "Retirada",
  expired: "Caducada",
};

interface CardProps {
  runId: string;
  card: InteractionCardModel;
  enabled: boolean;
  onAnswered(interactionId: string): void;
}

interface FormProps<T> {
  interaction: T;
  send(answer: Answer): void;
}

export function InteractionCard({
  runId,
  card,
  enabled,
  onAnswered,
}: CardProps) {
  const { interaction, status } = card;
  const titleId = useId();
  const [sending, setSending] = useState(false);
  const { message, setMessage, fail } = useFailure();
  const open = status === "open";
  const canAnswer = enabled && open && !sending;

  const send = (answer: Answer) => {
    if (!canAnswer) {
      return;
    }
    setSending(true);
    setMessage(null);
    api
      .answer(runId, interaction.id, answer)
      .then(() => onAnswered(interaction.id))
      .catch(fail)
      .finally(() => setSending(false));
  };

  return (
    <article
      aria-labelledby={titleId}
      data-interaction-id={interaction.id}
      tabIndex={-1}
      className={`flex flex-col gap-4 rounded-card bg-surface p-6 ${open ? "shadow-raised" : "inset-shadow-control"} ${focusRing}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <h3 id={titleId} className="font-semibold">
          {KIND_LABELS[interaction.kind]}
        </h3>
        <p
          className={
            open
              ? "flex items-center gap-2 font-semibold text-accent-strong"
              : "text-muted"
          }
        >
          {open && (
            <span
              aria-hidden="true"
              className="size-2 rounded-full bg-accent"
            />
          )}
          {STATUS_LABELS[status]}
        </p>
      </header>
      {interaction.sourceAgentId !== null && (
        <p className="text-sm text-muted">
          Origen: <span className="font-mono">{interaction.sourceAgentId}</span>
        </p>
      )}
      <fieldset disabled={!canAnswer} className="flex flex-col gap-4">
        {interaction.kind === "question" ? (
          <QuestionForm
            interaction={interaction}
            send={send}
            reject={setMessage}
          />
        ) : (
          <PermissionForm interaction={interaction} send={send} />
        )}
      </fieldset>
      {message !== null && (
        <p role="alert" className={alertClass}>
          {message}
        </p>
      )}
    </article>
  );
}

function QuestionForm({
  interaction,
  send,
  reject,
}: FormProps<Question> & { reject(message: string): void }) {
  const [drafts, setDrafts] = useState<QuestionDrafts>({});

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const built = buildQuestionAnswer(interaction, drafts);
    if (built.ok) {
      send(built.answer);
    } else {
      reject(built.error);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-6">
      {interaction.questions.map((item) => (
        <QuestionField
          key={item.id}
          item={item}
          draft={draftFor(drafts, item.id)}
          onChange={(draft) =>
            setDrafts((current) => ({ ...current, [item.id]: draft }))
          }
        />
      ))}
      <div className="flex flex-wrap gap-4">
        <button type="submit" className={buttonClass}>
          Responder
        </button>
        <button
          type="button"
          className={buttonClass}
          onClick={() => send({ kind: "question", dismiss: true })}
        >
          Descartar pregunta
        </button>
      </div>
    </form>
  );
}

interface FieldProps {
  item: QuestionItem;
  draft: QuestionDraft;
  onChange(draft: QuestionDraft): void;
}

function QuestionField({ item, draft, onChange }: FieldProps) {
  const name = useId();
  const type = item.multiSelect ? "checkbox" : "radio";
  const optionClass = "flex items-start gap-3 rounded-control px-4 py-3";

  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="font-semibold">{item.title}</legend>
      <p>{item.prompt}</p>
      {item.multiSelect && (
        <p className="text-sm text-muted">Puedes elegir varias opciones.</p>
      )}
      {item.options.map((option) => (
        <label key={option.id} className={optionClass}>
          <input
            type={type}
            name={name}
            className={`mt-1 ${choiceClass}`}
            checked={draft.optionIds.includes(option.id)}
            onChange={() => onChange(chooseOption(item, draft, option.id))}
          />
          <span className="flex flex-col">
            <span>{option.label}</span>
            {option.description !== "" && (
              <span className="text-sm text-muted">{option.description}</span>
            )}
          </span>
        </label>
      ))}
      {item.allowFreeText && (
        <label className={optionClass}>
          <input
            type={type}
            name={name}
            className={`mt-1 ${choiceClass}`}
            checked={draft.other}
            onChange={() => onChange(chooseOther(item, draft))}
          />
          <span>Otro</span>
        </label>
      )}
      {draft.other && (
        <textarea
          aria-label={`Tu respuesta a «${item.title}»`}
          rows={3}
          className={fieldClass}
          value={draft.text}
          onChange={(event) => onChange({ ...draft, text: event.target.value })}
        />
      )}
    </fieldset>
  );
}

function PermissionForm({ interaction, send }: FormProps<Permission>) {
  const [remember, setRemember] = useState(false);
  const decide = (decision: "allow" | "deny") =>
    send(permissionAnswer(interaction, decision, remember));

  return (
    <div className="flex flex-col gap-4">
      <p>
        Herramienta:{" "}
        <span className="font-mono font-semibold">{interaction.tool}</span>
      </p>
      <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-control p-4 font-mono text-sm inset-shadow-sunken">
        {interaction.inputSummary}
      </pre>
      {interaction.rememberRules.length > 0 && (
        <div className="flex flex-col gap-2">
          <label className="flex items-center gap-3">
            <input
              type="checkbox"
              className={choiceClass}
              checked={remember}
              onChange={(event) => setRemember(event.target.checked)}
            />
            Recordar este permiso durante la sesión
          </label>
          <ul
            aria-label="Reglas que se recordarán"
            className="flex flex-col gap-1 pl-7 font-mono text-sm"
          >
            {interaction.rememberRules.map((rule, index) => (
              <li key={index}>
                {rule.ruleContent === null
                  ? rule.toolName
                  : `${rule.toolName}(${rule.ruleContent})`}
              </li>
            ))}
          </ul>
        </div>
      )}
      <div className="flex flex-wrap gap-4">
        <button
          type="button"
          className={buttonClass}
          onClick={() => decide("allow")}
        >
          {remember ? "Permitir en esta sesión" : "Permitir una vez"}
        </button>
        <button
          type="button"
          className={buttonClass}
          onClick={() => decide("deny")}
        >
          Denegar
        </button>
      </div>
      <p className="text-sm text-muted">
        Si deniegas, el orquestador recibe un mensaje de denegación.
      </p>
    </div>
  );
}
