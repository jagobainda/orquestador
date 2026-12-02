import { useId, useState, type FormEvent, type KeyboardEvent } from "react";

import { api } from "../../api/client";
import { useApp } from "../../app/AppContext";
import { alertClass, buttonClass, errorText, fieldClass } from "./ui";

interface Outgoing {
  messageId: string;
  text: string;
  error: string | null;
}

export function Composer({
  runId,
  enabled,
}: {
  runId: string;
  enabled: boolean;
}) {
  const { notifyError } = useApp();
  const inputId = useId();
  const hintId = useId();
  const [draft, setDraft] = useState("");
  const [outbox, setOutbox] = useState<Outgoing[]>([]);

  const update = (messageId: string, error: string | null) =>
    setOutbox((current) =>
      current.map((entry) =>
        entry.messageId === messageId ? { ...entry, error } : entry,
      ),
    );
  const remove = (messageId: string) =>
    setOutbox((current) =>
      current.filter((entry) => entry.messageId !== messageId),
    );

  const deliver = ({ messageId, text }: Outgoing) => {
    update(messageId, null);
    api
      .sendMessage(runId, messageId, text)
      .then(() => remove(messageId))
      .catch((error: unknown) => {
        notifyError(error);
        update(messageId, errorText(error));
      });
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (draft.trim() === "") {
      return;
    }
    const entry = { messageId: crypto.randomUUID(), text: draft, error: null };
    setOutbox((current) => [...current, entry]);
    setDraft("");
    deliver(entry);
  };

  const submitOnShortcut = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      event.currentTarget.form?.requestSubmit();
    }
  };

  return (
    <div className="flex flex-col gap-4">
      {outbox.length > 0 && (
        <ul aria-label="Mensajes enviados" className="flex flex-col gap-3">
          {outbox.map((entry) => (
            <li
              key={entry.messageId}
              className="flex flex-col gap-2 rounded-control p-4 shadow-control"
            >
              <p className="whitespace-pre-wrap break-words">{entry.text}</p>
              {entry.error === null ? (
                <p role="status" className="text-sm text-muted">
                  Enviando…
                </p>
              ) : (
                <>
                  <p role="alert" className={alertClass}>
                    {entry.error}
                  </p>
                  <div className="flex flex-wrap gap-3">
                    <button
                      type="button"
                      className={buttonClass}
                      onClick={() => deliver(entry)}
                    >
                      Reintentar
                    </button>
                    <button
                      type="button"
                      className={buttonClass}
                      onClick={() => remove(entry.messageId)}
                    >
                      Descartar
                    </button>
                  </div>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={submit} className="flex flex-col gap-3">
        <label htmlFor={inputId} className="font-semibold">
          Mensaje para el orquestador
        </label>
        <textarea
          id={inputId}
          aria-describedby={hintId}
          rows={3}
          className={fieldClass}
          value={draft}
          disabled={!enabled}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={submitOnShortcut}
        />
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p id={hintId} className="text-sm text-muted">
            {enabled
              ? "Ctrl+Intro para enviar."
              : "La ejecución no admite mensajes ahora."}
          </p>
          <button
            type="submit"
            className={buttonClass}
            disabled={!enabled || draft.trim() === ""}
          >
            Enviar
          </button>
        </div>
      </form>
    </div>
  );
}
