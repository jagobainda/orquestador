import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type LiHTMLAttributes,
  type ReactNode,
} from "react";

import type { Worker } from "../../api/types";
import { useApp } from "../../app/AppContext";
import { isRunLive, type RunProjection } from "../../app/runState";
import { alertClass, choiceClass, focusRing } from "../chat/ui";
import { RUN_STATE_LABELS } from "../projects/projects";
import { ProviderMarker } from "../providers/ProviderMarker";
import {
  CONSOLE_STATE_LABELS,
  consoleDuration,
  consoleLabel,
  type ConsoleNode,
} from "./consoles";
import { finishedConsoles, isShown, runTree, type RunTreeNode } from "./tree";
import { WorkerTranscript, WorkerView } from "./WorkerView";
import {
  focusTarget,
  formatClock,
  isWorkerLive,
  modelLine,
  roleLabel,
  runDuration,
  STATE_LABELS,
  treeKeyAction,
  visibleRows,
  workerDuration,
  type TreeAction,
  type TreeRow,
} from "./workers";

const headerFocusRing =
  "outline-none [&:focus-visible>div>header]:outline-2 [&:focus-visible>div>header]:outline-offset-4 [&:focus-visible>div>header]:outline-accent-strong";

const raisedRow =
  "rounded-control bg-surface transition-shadow duration-180 ease-control contrast-more:border contrast-more:border-muted motion-reduce:transition-none";

const nodeRow = (focused: boolean) =>
  `${raisedRow} ${focused ? "inset-shadow-control ring-2 ring-accent-strong" : "shadow-control"}`;

type ItemAttributes = LiHTMLAttributes<HTMLLIElement> & {
  "data-node-id": string;
};

type Filter = "completed" | "transcript";

type Filters = Record<Filter, ReadonlySet<string>>;

interface TreeContext {
  rows: ReadonlyMap<string, TreeRow>;
  focusedId: string;
  now: number;
  transcript: RunProjection["transcript"];
  filters: Filters;
  providerColor(providerId: string): string | undefined;
  onAction(action: TreeAction): void;
  onFilter(filter: Filter, id: string): void;
}

function useNow(ticking: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!ticking) {
      return;
    }
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [ticking]);
  return now;
}

function toggled(ids: ReadonlySet<string>, id: string): ReadonlySet<string> {
  const next = new Set(ids);
  if (!next.delete(id)) {
    next.add(id);
  }
  return next;
}

interface RunTreeProps {
  projection: RunProjection;
  visible: boolean;
}

function focusNode(tree: HTMLElement | null, id: string) {
  tree
    ?.querySelector<HTMLElement>(`[data-node-id="${CSS.escape(id)}"]`)
    ?.focus();
}

export function RunTree({ projection, visible }: RunTreeProps) {
  const { providers } = useApp();
  const treeRef = useRef<HTMLUListElement>(null);
  const root = useMemo(() => runTree(projection), [projection]);
  const [focusedId, setFocusedId] = useState(root.id);
  const [folded, setFolded] = useState<ReadonlySet<string>>(new Set());
  const [filters, setFilters] = useState<Filters>({
    completed: new Set(),
    transcript: new Set(),
  });
  const now = useNow(
    visible &&
      (isRunLive(projection.run.state) ||
        projection.workers.some((worker) => isWorkerLive(worker.state))),
  );
  const allRows = useMemo(
    () => visibleRows<RunTreeNode>([root], new Set()),
    [root],
  );
  const rows = useMemo(
    () =>
      visibleRows<RunTreeNode>([root], folded, (node) =>
        isShown(node, filters.completed),
      ),
    [root, folded, filters.completed],
  );
  const current = focusTarget(rows, allRows, focusedId);
  useEffect(() => {
    if (current === focusedId) {
      return;
    }
    setFocusedId(current);
    if (document.activeElement === document.body) {
      focusNode(treeRef.current, current);
    }
  }, [current, focusedId]);
  const onAction = (action: TreeAction) =>
    action.type === "select"
      ? setFocusedId(action.id)
      : setFolded((ids) => toggled(ids, action.id));
  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    if (!(event.target as HTMLElement).matches('[role="treeitem"]')) {
      return;
    }
    const action = treeKeyAction(rows, current, event.key);
    if (action === null) {
      return;
    }
    event.preventDefault();
    onAction(action);
    if (action.type === "select") {
      focusNode(event.currentTarget, action.id);
    }
  };
  const tree: TreeContext = {
    rows: new Map(rows.map((row) => [row.id, row])),
    focusedId: current,
    now,
    transcript: projection.transcript,
    filters,
    providerColor: (providerId) =>
      providers?.providers.find((provider) => provider.id === providerId)
        ?.color,
    onAction,
    onFilter: (filter, id) =>
      setFilters((previous) => ({
        ...previous,
        [filter]: toggled(previous[filter], id),
      })),
  };

  return (
    <ul
      ref={treeRef}
      role="tree"
      aria-label="Árbol de subagentes"
      onKeyDown={onKeyDown}
      className="min-h-0 flex-1 overflow-auto p-4"
    >
      <TreeNodeItem node={root} tree={tree} />
    </ul>
  );
}

function TreeNodeItem({
  node,
  tree,
}: {
  node: RunTreeNode;
  tree: TreeContext;
}) {
  const row = tree.rows.get(node.id);
  if (row === undefined) {
    return null;
  }
  const focused = node.id === tree.focusedId;
  const itemProps: ItemAttributes = {
    role: "treeitem",
    "data-node-id": node.id,
    "aria-level": row.level,
    "aria-posinset": row.posInSet,
    "aria-setsize": row.setSize,
    "aria-selected": focused,
    tabIndex: focused ? 0 : -1,
    onFocus: (event) => {
      if (event.target === event.currentTarget) {
        tree.onAction({ type: "select", id: node.id });
      }
    },
  };

  if (node.kind === "console") {
    return (
      <li
        {...itemProps}
        className={`flex flex-col px-4 py-2 ${nodeRow(focused)} ${focusRing}`}
      >
        <ConsoleLine node={node.console} now={tree.now} />
      </li>
    );
  }
  return <BranchItem node={node} row={row} tree={tree} itemProps={itemProps} />;
}

interface BranchProps {
  node: Exclude<RunTreeNode, { kind: "console" }>;
  row: TreeRow;
  tree: TreeContext;
  itemProps: ItemAttributes;
}

const childGrid =
  "grid grid-cols-[repeat(auto-fill,minmax(min(100%,22rem),1fr))] gap-6";

function BranchItem({ node, row, tree, itemProps }: BranchProps) {
  const headerId = useId();
  const focused = node.id === tree.focusedId;
  const consoles = node.children.filter(
    (child) => child.kind === "console" && tree.rows.has(child.id),
  );
  const agents = node.children.filter((child) => child.kind !== "console");
  const isFolded = row.folded === true;

  return (
    <li
      {...itemProps}
      aria-labelledby={headerId}
      className={`flex min-w-0 flex-col gap-6 ${headerFocusRing}`}
    >
      <div
        className={`flex flex-col gap-3 ${node.kind === "root" ? "max-w-3xl" : ""}`}
      >
        <header
          id={headerId}
          className={`flex cursor-pointer gap-2 py-2 pr-4 pl-2 ${nodeRow(focused)}`}
        >
          <span
            aria-hidden="true"
            className="w-4 shrink-0 text-center text-muted"
            onClick={() => tree.onAction({ type: "toggle", id: node.id })}
          >
            {isFolded ? "▸" : "▾"}
          </span>
          {node.kind === "root" ? (
            <NodeSummary
              title="Orquestador"
              worker={node.worker}
              state={RUN_STATE_LABELS[node.run.state]}
              duration={runDuration(node.run, tree.now)}
              tree={tree}
            />
          ) : (
            <NodeSummary
              title={roleLabel(node.worker.role)}
              worker={node.worker}
              state={STATE_LABELS[node.worker.state]}
              duration={workerDuration(node.worker, tree.now)}
              tree={tree}
            />
          )}
          {isFolded && <span className="sr-only"> · contenido plegado</span>}
        </header>
        {!isFolded && (
          <>
            {node.kind === "agent" && <WorkerView worker={node.worker} />}
            {node.kind === "root" && node.children.length === 0 && (
              <p className="text-muted">
                Aún no hay subagentes en esta ejecución.
              </p>
            )}
            <NodeFilters node={node} tree={tree} />
            {node.kind === "agent" && tree.filters.transcript.has(node.id) && (
              <WorkerTranscript
                worker={node.worker}
                transcript={tree.transcript}
              />
            )}
            {consoles.length > 0 && (
              <Group className="flex flex-col gap-3">
                {consoles.map((child) => (
                  <TreeNodeItem key={child.id} node={child} tree={tree} />
                ))}
              </Group>
            )}
          </>
        )}
      </div>
      {agents.length > 0 && (
        <Group
          className={`${childGrid} ${node.kind === "agent" ? "pl-6" : ""}`}
        >
          {agents.map((child) => (
            <TreeNodeItem key={child.id} node={child} tree={tree} />
          ))}
        </Group>
      )}
    </li>
  );
}

function NodeFilters({
  node,
  tree,
}: {
  node: BranchProps["node"];
  tree: TreeContext;
}) {
  const finished = finishedConsoles(node);
  if (finished === 0 && node.kind === "root") {
    return null;
  }
  return (
    <div className="flex flex-wrap gap-x-6 gap-y-2 text-sm">
      {finished > 0 && (
        <FilterChoice
          label={`Mostrar completadas (${finished})`}
          filter="completed"
          id={node.id}
          tree={tree}
        />
      )}
      {node.kind === "agent" && (
        <FilterChoice
          label="Mostrar conversación"
          filter="transcript"
          id={node.id}
          tree={tree}
        />
      )}
    </div>
  );
}

function FilterChoice({
  label,
  filter,
  id,
  tree,
}: {
  label: string;
  filter: Filter;
  id: string;
  tree: TreeContext;
}) {
  return (
    <label className="flex items-center gap-2">
      <input
        type="checkbox"
        className={choiceClass}
        checked={tree.filters[filter].has(id)}
        onChange={() => tree.onFilter(filter, id)}
      />
      {label}
    </label>
  );
}

function Group({
  className,
  children,
}: {
  className: string;
  children: ReactNode;
}) {
  return (
    <ul role="group" className={className}>
      {children}
    </ul>
  );
}

interface SummaryProps {
  title: string;
  worker: Worker | null;
  state: string;
  duration: number | null;
  tree: TreeContext;
}

function NodeSummary({ title, worker, state, duration, tree }: SummaryProps) {
  const color =
    worker === null ? undefined : tree.providerColor(worker.provider);
  return (
    <span className="flex min-w-0 flex-col">
      <span className="font-semibold">{title}</span>
      {worker !== null && (
        <span className="flex items-center gap-2 text-sm text-muted">
          {color !== undefined && <ProviderMarker color={color} />}
          <span className="min-w-0 break-words">{modelLine(worker)}</span>
        </span>
      )}
      <span className="text-sm">
        <span className={alertClass}>{state}</span>
        {duration !== null && (
          <span className="text-muted"> · {formatClock(duration)}</span>
        )}
      </span>
    </span>
  );
}

function ConsoleLine({ node, now }: { node: ConsoleNode; now: number }) {
  const label = consoleLabel(node);
  const duration = consoleDuration(node, now);
  return (
    <>
      <span className="flex min-w-0 items-baseline gap-2">
        <span className="shrink-0 font-semibold">Consola</span>
        <span title={label} className="min-w-0 flex-1 truncate">
          {label}
        </span>
        <span className={`shrink-0 text-sm ${alertClass}`}>
          {CONSOLE_STATE_LABELS[node.state]}
        </span>
        {duration !== null && (
          <span className="shrink-0 text-sm text-muted">
            {formatClock(duration)}
          </span>
        )}
      </span>
      {node.description !== null && (
        <span
          title={node.command}
          className="truncate font-mono text-sm text-muted"
        >
          {node.command}
        </span>
      )}
    </>
  );
}
