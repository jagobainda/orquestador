import { useCallback, useState, type KeyboardEvent } from "react";

import { isApiError } from "../../api/client";
import { useApp } from "../../app/AppContext";

export const focusRing =
  "focus-visible:outline-2 focus-visible:outline-offset-4 focus-visible:outline-accent-strong";

export const cardClass = "rounded-card bg-surface p-6 shadow-raised";

export const buttonClass = `rounded-control bg-surface px-5 py-2 font-medium text-ink shadow-control transition-shadow duration-180 ease-control active:shadow-none active:inset-shadow-control disabled:cursor-not-allowed disabled:text-muted disabled:shadow-none contrast-more:border contrast-more:border-muted motion-reduce:transition-none ${focusRing}`;

export const fieldClass = `w-full rounded-control bg-surface px-4 py-3 text-ink inset-shadow-sunken placeholder:text-muted contrast-more:border contrast-more:border-muted ${focusRing}`;

export const choiceClass = `size-4 shrink-0 accent-accent-strong contrast-more:outline contrast-more:outline-muted ${focusRing}`;

export const alertClass = "font-medium text-accent-strong";

export const rowClass =
  "rounded-control shadow-control contrast-more:border contrast-more:border-muted";

export const noticeClass =
  "flex flex-col gap-3 rounded-control p-4 inset-shadow-control";

export const logClass = `overflow-y-auto rounded-card bg-surface p-6 inset-shadow-sunken ${focusRing}`;

export function errorText(error: unknown): string {
  return isApiError(error)
    ? error.message
    : "No se pudo contactar con el servidor.";
}

export function useFailure() {
  const { notifyError } = useApp();
  const [message, setMessage] = useState<string | null>(null);
  const fail = useCallback(
    (error: unknown) => {
      notifyError(error);
      setMessage(errorText(error));
    },
    [notifyError],
  );
  return { message, setMessage, fail };
}

export function submitOnShortcut(event: KeyboardEvent<HTMLTextAreaElement>) {
  if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
    event.preventDefault();
    event.currentTarget.form?.requestSubmit();
  }
}
