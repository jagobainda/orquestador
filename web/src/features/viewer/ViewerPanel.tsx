import { useEffect, useState } from "react";

import { useApp } from "../../app/AppContext";
import { workerTree, type RunProjection } from "../../app/runState";
import { cardClass } from "../chat/ui";
import { WorkerTree } from "./WorkerTree";
import { WorkerView } from "./WorkerView";
import { isWorkerLive, visibleRows, type TreeAction } from "./workers";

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

export function ViewerPanel() {
  const { state } = useApp();
  const projection = state.activeRun;

  return (
    <section
      aria-labelledby="viewer-title"
      className={`lg:min-h-0 lg:overflow-y-auto ${cardClass}`}
    >
      <h2 id="viewer-title" className="text-lg font-semibold">
        Subagentes
      </h2>
      {projection === null ? (
        <p className="mt-4 text-muted">
          Abre una ejecución para ver a sus trabajadores.
        </p>
      ) : (
        <Viewer key={projection.run.id} projection={projection} />
      )}
    </section>
  );
}

function Viewer({ projection }: { projection: RunProjection }) {
  const { workers, transcript } = projection;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const now = useNow(workers.some((worker) => isWorkerLive(worker.state)));
  const rows = visibleRows(workerTree(workers), collapsed);

  if (rows.length === 0) {
    return (
      <p className="mt-4 text-muted">
        Aún no hay trabajadores en esta ejecución.
      </p>
    );
  }
  const selected =
    workers.find((worker) => worker.id === selectedId) ?? rows[0].worker;
  const onAction = (action: TreeAction) =>
    action.type === "select"
      ? setSelectedId(action.id)
      : setCollapsed((current) => toggled(current, action.id));

  return (
    <div className="mt-4 flex flex-col gap-8">
      <WorkerTree
        rows={rows}
        selectedId={selected.id}
        now={now}
        onAction={onAction}
      />
      <WorkerView
        key={selected.id}
        worker={selected}
        transcript={transcript}
        now={now}
      />
    </div>
  );
}
