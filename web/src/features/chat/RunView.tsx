import { useCallback, useEffect, useId, useRef, type RefObject } from "react";

import { api } from "../../api/client";
import {
  isRunLive,
  type PendingInteraction,
  type RunEntry,
  type RunProjection,
} from "../../app/runState";
import { pendingLabel } from "../projects/projects";
import { RunTree } from "../viewer/RunTree";
import { ChatPanel } from "./ChatPanel";
import { RunStatus } from "./RunStatus";
import { alertClass, buttonClass, useFailure } from "./ui";

interface RunViewProps {
  entry: RunEntry;
  visible: boolean;
  onNew(): void;
}

export function RunView({ entry, visible, onNew }: RunViewProps) {
  if (entry.projection === null) {
    return (
      <p role="status" className="text-muted">
        Cargando ejecución…
      </p>
    );
  }
  return (
    <LoadedRun projection={entry.projection} visible={visible} onNew={onNew} />
  );
}

function useOpenOnArrival(
  interactions: PendingInteraction[],
  visible: boolean,
  dialog: RefObject<HTMLDialogElement | null>,
  open: () => void,
) {
  const known = useRef<ReadonlySet<string>>(new Set());
  const target = useRef<string | null>(null);
  const ids = interactions.map((interaction) => interaction.id).join(" ");
  useEffect(() => {
    const current = ids === "" ? [] : ids.split(" ");
    const arrived = current.find((id) => !known.current.has(id));
    known.current = new Set(current);
    if (arrived !== undefined && visible && dialog.current?.open === false) {
      open();
      target.current = arrived;
    }
  }, [ids, visible, dialog, open]);
  useEffect(() => {
    if (target.current === null || dialog.current?.open !== true) {
      target.current = null;
      return;
    }
    const card = dialog.current.querySelector<HTMLElement>(
      `[data-interaction-id="${CSS.escape(target.current)}"]`,
    );
    if (card !== null) {
      target.current = null;
      card.focus();
    }
  });
}

function useCloseWhenHidden(
  visible: boolean,
  dialog: RefObject<HTMLDialogElement | null>,
) {
  useEffect(() => {
    if (!visible) {
      dialog.current?.close();
    }
  }, [visible, dialog]);
}

interface LoadedRunProps {
  projection: RunProjection;
  visible: boolean;
  onNew(): void;
}

function LoadedRun({ projection, visible, onNew }: LoadedRunProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  const titleId = useId();
  const { message, fail } = useFailure();
  const { run, interactions } = projection;
  const pending = interactions.length;
  const openDialog = useCallback(() => {
    opener.current = document.activeElement;
    dialogRef.current?.showModal();
  }, []);
  const returnFocus = () => {
    const active = document.activeElement;
    if (
      active === null ||
      active === document.body ||
      active === opener.current
    ) {
      buttonRef.current?.focus();
    }
  };
  useOpenOnArrival(interactions, visible, dialogRef, openDialog);
  useCloseWhenHidden(visible, dialogRef);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-6">
      <div className="flex flex-wrap items-center gap-4">
        <button
          ref={buttonRef}
          type="button"
          className={buttonClass}
          onClick={openDialog}
        >
          Orquestador
          {pending > 0 && (
            <>
              {" "}
              <span className={alertClass}>{pendingLabel(pending)}</span>
            </>
          )}
        </button>
        {!isRunLive(run.state) && (
          <button type="button" className={buttonClass} onClick={onNew}>
            Nueva ejecución
          </button>
        )}
      </div>
      <RunTree projection={projection} visible={visible} />
      <dialog
        ref={dialogRef}
        aria-labelledby={titleId}
        onClose={returnFocus}
        className="m-auto max-h-[90vh] w-full max-w-4xl overflow-y-auto rounded-card bg-surface p-8 text-ink shadow-raised backdrop:bg-shade/80 open:flex open:flex-col open:gap-6"
      >
        <div className="flex flex-wrap items-center justify-between gap-4">
          <h2 id={titleId} className="text-lg font-semibold">
            Conversación del orquestador
          </h2>
          <button
            type="button"
            className={buttonClass}
            onClick={() => dialogRef.current?.close()}
          >
            Cerrar
          </button>
        </div>
        <RunStatus
          run={run}
          pending={pending}
          onStop={() => api.stopRun(run.id).catch(fail)}
        />
        {message !== null && (
          <p role="alert" className={alertClass}>
            {message}
          </p>
        )}
        <ChatPanel projection={projection} />
      </dialog>
    </div>
  );
}
