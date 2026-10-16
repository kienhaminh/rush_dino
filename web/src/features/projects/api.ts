import { request, segment } from "../../lib/http";
export type Project = {
  id: string;
  name: string;
  description: string;
  path: string;
  workflowCount: number;
  pmAgentId: string | null;
  pmState: string | null;
  dailyUsdCap: number | null;
};
export type ProjectDetail = {
  project: Project & { folders: { id: string; name: string; path: string }[] };
  workflows: { workflowId: string; objective: string; state: string }[];
  activity: ProjectActivity[];
};
export type ProjectActivity = {
  id: string;
  title: string;
  state: string;
  kind?: string;
  createdAt?: string;
  completedAt?: string | null;
  conversationId?: string;
  executions?: {
    total: number;
    running: number;
    failed: number;
    unknown: number;
    cleanupUnconfirmed: number;
  } | null;
};
export type WorkflowSummary = {
  workflowId: string;
  objective: string;
  state: string;
};
export type ProjectInput = {
  name: string;
  description: string;
  path: string;
  dailyUsdCap: number | null;
};
export const projectKeys = {
  all: ["projects"] as const,
  detail: (id: string) => ["projects", id] as const,
};
export const workflowKeys = {
  all: ["workflows"] as const,
};
export const projectsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: Project[] }>("/api/projects", { signal }),
  get: (id: string, signal?: AbortSignal) =>
    request<ProjectDetail>(`/api/projects/${segment(id)}`, { signal }),
  create: (body: ProjectInput) =>
    request<Project>("/api/projects", { method: "POST", body }),
  update: (id: string, body: ProjectInput) =>
    request<Project>(`/api/projects/${segment(id)}`, { method: "PATCH", body }),
  linkWorkflow: (id: string, workflowId: string) =>
    request<{ ok: boolean }>(`/api/projects/${segment(id)}/workflows`, {
      method: "POST",
      body: { workflowId },
    }),
  remove: (id: string) =>
    request(`/api/projects/${segment(id)}`, { method: "DELETE" }),
};
export const workflowsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: WorkflowSummary[] }>("/api/workflows", { signal }),
};
