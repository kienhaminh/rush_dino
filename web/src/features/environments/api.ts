import { request, segment } from "../../lib/http";

export type EnvironmentState =
  "provisioning" | "ready" | "stopped" | "failed" | "handed_off" | "discarded";

export type EnvironmentService = {
  name: string;
  primary: boolean;
  port: number | null;
  running: boolean;
  state: "starting" | "running" | "stopped" | "failed";
};

export type Environment = {
  id: string;
  project_id: string;
  branch: string;
  base_commit: string;
  base_ref: string | null;
  candidate_commit: string | null;
  state: EnvironmentState;
  services: EnvironmentService[];
  error: string | null;
  data_strategy: string;
  pr_url: string | null;
  created_at: string;
  expires_at: string | null;
  url: string | null;
  direct_url: string | null;
};

export type HandoffPreflight = {
  base_ref: string | null;
  checkout_branch: string | null;
  checkout_dirty: boolean;
  worktree_dirty: boolean;
  stale: boolean;
  branch_merged: boolean;
  remote_url: string | null;
  gh: "missing" | "signed_out" | "ready";
  pr_url: string | null;
};

export type HandoffAction = "pull_request" | "merge" | "discard";

export type HandoffResult = {
  environment: Environment;
  outcome: {
    action: string;
    pr_url: string | null;
    compare_url: string | null;
    changed: boolean;
  };
};

export const environmentKeys = {
  task: (taskId: string) => ["environments", "task", taskId] as const,
  preflight: (id: string) => ["environments", "preflight", id] as const,
  logs: (id: string, service: string) =>
    ["environments", "logs", id, service] as const,
};

export const environmentsApi = {
  forTask: (taskId: string, signal?: AbortSignal) =>
    request<{ items: Environment[] }>(
      `/api/environments?taskId=${segment(taskId)}`,
      { signal },
    ),
  start: (id: string) =>
    request<Environment>(`/api/environments/${segment(id)}/start`, {
      method: "POST",
    }),
  stop: (id: string) =>
    request<Environment>(`/api/environments/${segment(id)}/stop`, {
      method: "POST",
    }),
  logs: (id: string, service: string, signal?: AbortSignal) =>
    request<{ text: string }>(
      `/api/environments/${segment(id)}/logs?service=${segment(service)}&lines=80`,
      { signal },
    ),
  preflight: (id: string, signal?: AbortSignal) =>
    request<HandoffPreflight>(`/api/environments/${segment(id)}/handoff`, {
      signal,
    }),
  handoff: (
    id: string,
    body: { action: HandoffAction; base?: string; delete_branch?: boolean },
  ) =>
    request<HandoffResult>(`/api/environments/${segment(id)}/handoff`, {
      method: "POST",
      body,
    }),
};
