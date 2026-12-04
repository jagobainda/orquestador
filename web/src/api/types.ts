export type Timestamp = string;

export type ErrorCode =
  | "invalid_request"
  | "authentication_required"
  | "forbidden_origin"
  | "not_found"
  | "revision_conflict"
  | "run_inactive"
  | "run_paused"
  | "run_not_paused"
  | "interaction_stale"
  | "import_stale"
  | "host_busy"
  | "project_busy"
  | "invalid_model"
  | "message_conflict"
  | "body_too_large"
  | "invalid_host"
  | "invalid_path"
  | "invalid_data"
  | "provider_unverified"
  | "revision_required"
  | "internal_error";

export interface ErrorBody {
  error: { code: ErrorCode; message: string };
}

export interface Capabilities {
  nativeFolderPicker: boolean;
}

export interface Project {
  id: string;
  path: string;
  lastOpenedAt: Timestamp;
}

export type RunState =
  | "starting"
  | "running"
  | "idle"
  | "awaiting_input"
  | "paused"
  | "stopping"
  | "completed"
  | "failed"
  | "canceled"
  | "interrupted";

export interface Run {
  id: string;
  projectId: string;
  state: RunState;
  startedAt: Timestamp;
  endedAt: Timestamp | null;
  hostSessionId: string | null;
  resumeCommand: string | null;
}

export interface ActiveRun {
  runId: string;
  projectId: string;
  state: RunState;
  pendingInteractions: number;
}

export interface RunStart {
  projectId: string;
  prompt: string;
  model: string;
}

export interface OrchestratorModel {
  id: string;
  name: string;
}

export interface OrchestratorModels {
  models: OrchestratorModel[];
  defaultModel: string | null;
}

export type WorkerRole =
  | "orchestrator"
  | "exploration"
  | "implementation"
  | "integration"
  | "review";

export type WorkerState =
  | "starting"
  | "running"
  | "completed"
  | "failed"
  | "timed_out"
  | "canceled"
  | "unknown";

export interface Worker {
  id: string;
  parentId: string | null;
  phase: string | null;
  role: WorkerRole | null;
  provider: string;
  model: string | null;
  effort: string | null;
  selectionReason: string | null;
  state: WorkerState;
  startedAt: Timestamp | null;
  durationMs: number | null;
  exitCode: number | null;
  assignedFiles: string[];
  report: string | null;
}

export interface ProviderQuota {
  budgetId: string;
  remainingPct: number | null;
  blocked: boolean;
  observedAt: Timestamp | null;
  source: string | null;
}

export interface Provider {
  id: string;
  name: string;
  color: string;
  icon: string;
  enabled: boolean;
  verification: string;
  canEnable: boolean;
  disabledReason: string | null;
  quotas: ProviderQuota[];
}

export interface Stat {
  provider: string;
  model: string;
  version: string | null;
  category: string;
  tasks: number;
  nEff: number;
  mean: number;
  lcb: number;
  reliability: number | null;
  medianDurationS: number | null;
  medianQuota: Record<string, number>;
  averageComplexity: number | null;
  contradictions: number;
  sources: string[];
  operationalFailures: number;
}

interface EventEnvelope {
  id: string;
  runId: string;
  agentId: string;
  parentAgentId: string | null;
  role: WorkerRole | null;
  provider: string;
  model: string | null;
  effort: string | null;
  timestamp: Timestamp;
  receivedAt: Timestamp;
  timestampSource: "provider" | "received";
}

export interface ConsoleCall {
  command: string;
  description: string | null;
  background: boolean;
}

export type ConsoleOutcome = "succeeded" | "failed" | "canceled" | "unknown";

export type EventBody =
  | {
      kind: "message";
      content: {
        speaker: "user" | "assistant" | "system";
        text: string;
        provisional: boolean;
      };
    }
  | {
      kind: "tool_use";
      content: {
        callId: string;
        name: string;
        inputSummary: string;
        console?: ConsoleCall | null;
      };
    }
  | {
      kind: "tool_result";
      content: { callId: string; output: string; isError: boolean };
    }
  | {
      kind: "console_ended";
      content: {
        callId: string;
        outcome: ConsoleOutcome;
        exitCode: number | null;
        durationMs: number | null;
      };
    }
  | {
      kind: "result";
      content: {
        scope: "turn" | "worker";
        outcome: "succeeded" | "failed" | "timed_out" | "canceled";
        summary: string | null;
        exitCode: number | null;
      };
    }
  | {
      kind: "status";
      content: {
        state:
          | "starting"
          | "running"
          | "idle"
          | "awaiting_input"
          | "completed"
          | "failed"
          | "timed_out"
          | "canceled"
          | "interrupted"
          | "unknown";
        detail: string | null;
      };
    };

export type Event = EventEnvelope & EventBody;

export interface QuestionOption {
  id: string;
  label: string;
  description: string;
}

export interface QuestionItem {
  id: string;
  title: string;
  prompt: string;
  multiSelect: boolean;
  options: QuestionOption[];
  allowFreeText: boolean;
}

export interface Question {
  kind: "question";
  id: string;
  sourceAgentId: string | null;
  createdAt: Timestamp;
  questions: QuestionItem[];
}

export interface Permission {
  kind: "permission";
  id: string;
  sourceAgentId: string | null;
  createdAt: Timestamp;
  tool: string;
  inputSummary: string;
  rememberRules: RememberRule[];
}

export interface RememberRule {
  toolName: string;
  ruleContent: string | null;
}

export type Interaction = Question | Permission;

export interface InteractionRef {
  id: string;
  kind: Interaction["kind"];
}

export interface QuestionAnswer {
  kind: "question";
  answers: (
    | { questionId: string; optionIds: string[] }
    | { questionId: string; text: string }
  )[];
}

export interface QuestionDismissal {
  kind: "question";
  dismiss: true;
}

export interface PermissionAnswer {
  kind: "permission";
  decision: "allow" | "deny";
  remember: boolean;
}

export type Answer = QuestionAnswer | QuestionDismissal | PermissionAnswer;

export type Frame =
  | { seq: number; type: "worker.upserted"; data: Worker }
  | { seq: number; type: "transcript.upserted"; data: Event }
  | { seq: number; type: "run.updated"; data: Run }
  | {
      seq: number;
      type: "interaction.opened";
      data: Interaction | InteractionRef;
    }
  | {
      seq: number;
      type: "interaction.closed";
      data: { id: string; outcome: "answered" | "withdrawn" | "expired" };
    };

export interface StatsFilter {
  provider?: string;
  model?: string;
  category?: string;
}

export interface RunSnapshot {
  run: Run;
  workers: Worker[];
  interactions: Interaction[];
  cursor: number;
}

export interface EventPage {
  events: Frame[];
  next: number;
  hasMore: boolean;
}

export interface ImportPreview {
  importId: string;
  willReplace: boolean;
  sqliteUserVersion: number;
}
