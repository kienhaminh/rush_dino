import { request, segment } from "../../lib/http";
import type { ProcessDefinition } from "../processes/api";
import type { WorkflowAttempt, WorkflowGraph } from "../workflows/api";

export type WorkflowSelection = "auto" | "pinned" | "adaptive";

export type TaskState =
  | "draft"
  | "planning"
  | "running"
  | "needs_attention"
  | "completed"
  | "cancelling"
  | "cancelled";

export type TaskSummary = {
  id: string;
  version: number;
  title: string;
  request: string;
  criteria: string[];
  projectId: string;
  preferredProcessId: string | null;
  workflowSelection: WorkflowSelection;
  state: TaskState;
  reason: string | null;
  result: string | null;
  currentProcessName: string | null;
  /** The saved Workflow the latest phase runs; null for Task-local adaptive work. */
  currentProcessId: string | null;
  phaseCount: number;
  startedAt: string | null;
  createdAt: string;
  updatedAt: string;
  source?: "idea" | "written";
  preparation?: TaskPreparation | null;
};

export type PreparationState =
  "reading" | "asking" | "proposing" | "proposed" | "approved" | "cancelled";

export type ContextRef = { root: string; path: string };

export type PreparationQuestion = {
  id: string;
  prompt: string;
  options: string[];
  state: "pending" | "answered" | "skipped";
  answer: string | null;
};

export type TaskProposal = {
  title: string;
  request: string;
  criteria: string[];
  processId?: string | null;
  changes?: string | null;
};

export type PreparationCall = {
  stage: "clarify" | "propose";
  attempt: number;
  state: "planning" | "completed" | "needs_attention";
  reason: string | null;
  createdAt: string;
  updatedAt: string;
};

export type TaskPreparation = {
  state: PreparationState;
  idea: string;
  context: ContextRef[];
  questions: PreparationQuestion[];
  proposal: TaskProposal | null;
  approved: TaskProposal | null;
  calls: PreparationCall[];
  askedAt: string | null;
  proposedAt: string | null;
  approvedAt: string | null;
  createdAt: string;
  updatedAt: string;
};

export type TaskPhase = {
  id: string;
  ordinal: number;
  process: ProcessDefinition | null;
  workflowId: string | null;
  batches?: TaskWorkflowBatch[];
  state: string;
  summary: string | null;
  createdAt: string;
  updatedAt: string;
};

export type TaskWorkflowBatch = {
  ordinal: number;
  workflowId: string;
  state: string;
  summary?: string | null;
  reason?: string | null;
  graph?: WorkflowGraph;
  attempts?: WorkflowAttempt[];
};

export type TaskDetail = TaskSummary & {
  phases: TaskPhase[];
};

export type TaskDraftInput = {
  commandId: string;
  expectedVersion: number;
  title: string;
  request: string;
  criteria: string[];
  projectId: string;
  preferredProcessId?: string | null;
  workflowSelection?: WorkflowSelection;
};

export type TaskIdeaInput = {
  commandId: string;
  expectedVersion: number;
  projectId: string;
  idea: string;
  context: ContextRef[];
};

export type TaskCommand = {
  commandId: string;
  expectedVersion: number;
} & (
  | { action: "start" | "cancel" | "resume" }
  | { action: "answer"; questionId: string; answer?: string; skip?: boolean }
  | { action: "approve"; proposal: TaskProposal }
);

export const taskKeys = {
  all: ["tasks"] as const,
  list: (projectId = "") => ["tasks", "list", projectId] as const,
  detail: (id: string) => ["tasks", "detail", id] as const,
};

export function newTaskCommandId() {
  return (
    globalThis.crypto?.randomUUID?.() ??
    `task-${Date.now()}-${Math.random().toString(36).slice(2)}`
  );
}

export const tasksApi = {
  list: (projectId = "", signal?: AbortSignal) => {
    const query = new URLSearchParams();
    if (projectId) query.set("projectId", projectId);
    const suffix = query.size ? `?${query}` : "";
    return request<{ items: TaskSummary[] }>(`/api/tasks${suffix}`, { signal });
  },
  create: (body: TaskDraftInput) =>
    request<TaskDetail>("/api/tasks", { method: "POST", body }),
  createIdea: (body: TaskIdeaInput) =>
    request<TaskDetail>("/api/tasks/ideas", { method: "POST", body }),
  get: (id: string, signal?: AbortSignal) =>
    request<TaskDetail>(`/api/tasks/${segment(id)}`, { signal }),
  update: (id: string, body: TaskDraftInput) =>
    request<TaskDetail>(`/api/tasks/${segment(id)}`, {
      method: "PUT",
      body,
    }),
  command: (id: string, body: TaskCommand) =>
    request<TaskDetail>(`/api/tasks/${segment(id)}/commands`, {
      method: "POST",
      body,
    }),
};
