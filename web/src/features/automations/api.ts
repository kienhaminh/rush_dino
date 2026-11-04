import { request, segment } from "../../lib/http";

// Nested schedule/target fields keep the server's snake_case.
export type CronSchedule =
  | { kind: "every"; interval_seconds: number }
  | { kind: "at"; run_at: string }
  | { kind: "cron"; expr: string };

export type CronTarget =
  | {
      kind: "agent_turn";
      message: string;
      conversation_id?: string | null;
      title?: string | null;
      agent_id?: string | null;
    }
  | { kind: "workflow_run"; workflow_id: string; input?: string | null }
  | {
      kind: "task";
      project_id: string;
      title: string;
      request: string;
      criteria: string[];
      workflow_id: string;
    };

export type CronJobState = "active" | "paused" | "running" | "error";

export type CronJob = {
  id: string;
  name: string;
  description: string;
  schedule: CronSchedule;
  timezone: string | null;
  target: CronTarget;
  enabled: boolean;
  reentrant: boolean;
  state: CronJobState;
  lastRunAt: string | null;
  nextRunAt: string | null;
  lastError: string | null;
  createdAt: string;
  updatedAt: string;
  consecutiveFailures: number;
  failingRunIds: string[];
  pausedReason: string | null;
  pausedAt: string | null;
};

export type CronRunStatus = "running" | "ok" | "error" | "blocked";

export type CronRun = {
  id: string;
  jobId: string;
  status: CronRunStatus;
  triggerKind: string;
  summary: string | null;
  error: string | null;
  sessionId: string | null;
  workflowId: string | null;
  taskId: string | null;
  startedAt: string;
  completedAt: string | null;
  createdAt: string;
};

export type CreateCronJobInput = {
  name: string;
  description?: string;
  schedule: CronSchedule;
  target: CronTarget;
  enabled?: boolean;
  timezone?: string;
  reentrant?: boolean;
};

export const cronKeys = {
  all: ["cron"] as const,
  runs: (id: string) => ["cron", "runs", id] as const,
};

/** Shares the title bar's master-switch cache entry. */
export const killSwitchKey = ["system", "kill-switch"];

export const killSwitchApi = {
  get: (signal?: AbortSignal) =>
    request<{ engaged: boolean }>("/api/system/kill-switch", { signal }),
};

export const cronApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: CronJob[] }>("/api/cron", { signal }),
  create: (body: CreateCronJobInput) =>
    request<CronJob>("/api/cron", { method: "POST", body }),
  pause: (id: string) =>
    request<CronJob>(`/api/cron/${segment(id)}/pause`, { method: "POST" }),
  resume: (id: string) =>
    request<CronJob>(`/api/cron/${segment(id)}/resume`, { method: "POST" }),
  run: (id: string) =>
    request<{
      job: CronJob;
      sessionId: string | null;
      workflowId: string | null;
      taskId: string | null;
    }>(`/api/cron/${segment(id)}/run`, { method: "POST" }),
  runs: (id: string, limit: number, signal?: AbortSignal) =>
    request<{ items: CronRun[] }>(
      `/api/cron/${segment(id)}/runs?limit=${limit}`,
      { signal },
    ),
};
