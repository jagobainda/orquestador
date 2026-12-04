import type { Run, Worker } from "../../api/types";
import {
  isRunLive,
  workerTree,
  type RunProjection,
  type WorkerNode,
} from "../../app/runState";
import { ORCHESTRATOR_AGENT_ID } from "../chat/conversation";
import { consoleNodes, isConsoleLive, type ConsoleNode } from "./consoles";
import { compareStart, isWorkerLive } from "./workers";

export type RunTreeNode =
  | {
      kind: "root";
      id: string;
      run: Run;
      worker: Worker | null;
      children: RunTreeNode[];
    }
  | { kind: "agent"; id: string; worker: Worker; children: RunTreeNode[] }
  | { kind: "console"; id: string; console: ConsoleNode; children: [] };

export type RootNode = Extract<RunTreeNode, { kind: "root" }>;

export function runTree({ run, workers, transcript }: RunProjection): RootNode {
  const runLive = isRunLive(run.state);
  const endedAgents = new Set(
    workers
      .filter((worker) => !isWorkerLive(worker.state))
      .map((worker) => worker.id),
  );
  const consoles = consoleNodes(
    transcript,
    (agentId) => runLive && !endedAgents.has(agentId),
  );
  const branches = (agentId: string, agents: WorkerNode[]): RunTreeNode[] => [
    ...(consoles.get(agentId) ?? []).map(
      (node): RunTreeNode => ({
        kind: "console",
        id: node.id,
        console: node,
        children: [],
      }),
    ),
    ...[...agents]
      .sort((a, b) => compareStart(a.worker, b.worker))
      .map(
        (agent): RunTreeNode => ({
          kind: "agent",
          id: agent.worker.id,
          worker: agent.worker,
          children: branches(agent.worker.id, agent.children),
        }),
      ),
  ];
  const roots = workerTree(workers);
  const orchestrator = roots.find(
    (node) => node.worker.id === ORCHESTRATOR_AGENT_ID,
  );
  const agents = [
    ...(orchestrator?.children ?? []),
    ...roots.filter((node) => node !== orchestrator),
  ];
  return {
    kind: "root",
    id: ORCHESTRATOR_AGENT_ID,
    run,
    worker: orchestrator?.worker ?? null,
    children: branches(ORCHESTRATOR_AGENT_ID, agents),
  };
}

export function isShown(
  node: RunTreeNode,
  showsCompleted: ReadonlySet<string>,
): boolean {
  return (
    node.kind !== "console" ||
    isConsoleLive(node.console) ||
    showsCompleted.has(node.console.agentId)
  );
}

export function finishedConsoles(node: RunTreeNode): number {
  return node.children.filter(
    (child) => child.kind === "console" && !isConsoleLive(child.console),
  ).length;
}
