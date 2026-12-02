import type { KeyboardEvent } from "react";

import { useApp } from "../../app/AppContext";
import { alertClass, focusRing } from "../chat/ui";
import { ProviderMarker } from "../providers/ProviderMarker";
import {
  formatDuration,
  modelLine,
  roleLabel,
  STATE_LABELS,
  treeKeyAction,
  workerDuration,
  type TreeAction,
  type TreeRow,
} from "./workers";

const INDENT_CLASSES = ["ml-0", "ml-6", "ml-12", "ml-18", "ml-24"];

interface TreeProps {
  rows: TreeRow[];
  selectedId: string;
  now: number;
  onAction(action: TreeAction): void;
}

export function WorkerTree({ rows, selectedId, now, onAction }: TreeProps) {
  const { providers } = useApp();
  const colorOf = (providerId: string | null) =>
    providers?.providers.find((provider) => provider.id === providerId)?.color;
  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    const action = treeKeyAction(rows, selectedId, event.key);
    if (action === null) {
      return;
    }
    event.preventDefault();
    onAction(action);
    if (action.type === "select") {
      event.currentTarget
        .querySelector<HTMLElement>(
          `[data-worker-id="${CSS.escape(action.id)}"]`,
        )
        ?.focus();
    }
  };

  return (
    <ul
      role="tree"
      aria-label="Trabajadores de la ejecución"
      onKeyDown={onKeyDown}
      className="flex flex-col gap-3"
    >
      {rows.map((row) => (
        <TreeItem
          key={row.worker.id}
          row={row}
          selected={row.worker.id === selectedId}
          providerColor={colorOf(row.worker.provider)}
          now={now}
          onAction={onAction}
        />
      ))}
    </ul>
  );
}

interface ItemProps {
  row: TreeRow;
  selected: boolean;
  providerColor: string | undefined;
  now: number;
  onAction(action: TreeAction): void;
}

function TreeItem({ row, selected, providerColor, now, onAction }: ItemProps) {
  const { worker, expanded } = row;
  const duration = workerDuration(worker, now);
  const indent =
    INDENT_CLASSES[Math.min(row.level - 1, INDENT_CLASSES.length - 1)];

  return (
    <li
      role="treeitem"
      data-worker-id={worker.id}
      aria-level={row.level}
      aria-posinset={row.posInSet}
      aria-setsize={row.setSize}
      aria-selected={selected}
      aria-expanded={expanded ?? undefined}
      tabIndex={selected ? 0 : -1}
      onClick={() => onAction({ type: "select", id: worker.id })}
      className={`flex cursor-pointer gap-2 rounded-control bg-surface py-3 pr-4 pl-2 transition-shadow duration-180 ease-control contrast-more:border contrast-more:border-muted motion-reduce:transition-none ${indent} ${selected ? "inset-shadow-control ring-2 ring-accent-strong" : "shadow-control"} ${focusRing}`}
    >
      <span
        aria-hidden="true"
        className="w-4 shrink-0 text-center text-muted"
        onClick={() =>
          expanded !== null && onAction({ type: "toggle", id: worker.id })
        }
      >
        {expanded === null ? "" : expanded ? "▾" : "▸"}
      </span>
      <span className="flex min-w-0 flex-col">
        <span className="font-semibold">{roleLabel(worker.role)}</span>
        <span className="flex items-center gap-2 text-sm text-muted">
          {providerColor !== undefined && (
            <ProviderMarker color={providerColor} />
          )}
          <span className="min-w-0 break-words">{modelLine(worker)}</span>
        </span>
        <span className="text-sm">
          <span className={alertClass}>{STATE_LABELS[worker.state]}</span>
          {duration !== null && (
            <span className="text-muted"> · {formatDuration(duration)}</span>
          )}
        </span>
      </span>
    </li>
  );
}
