import { request, segment } from "../../lib/http";
import type { WorkflowGraph, WorkflowValidator } from "../workflows/api";

export type ProcessMode = "fixed" | "adaptive";
export type ProcessReviewState = "draft" | "approved" | "task_local";

export type ProcessDefinition = {
  id: string;
  version: number;
  name: string;
  purpose: string;
  instructions: string;
  completionCriteria: string[];
  mode?: ProcessMode | null;
  graph?: WorkflowGraph | null;
  validator?: WorkflowValidator | null;
  reviewState?: ProcessReviewState;
  enabled: boolean;
  maxNodes: number;
  createdAt: string;
  updatedAt: string;
};

export type ProcessInput = {
  name: string;
  purpose: string;
  instructions: string;
  completionCriteria: string[];
  mode?: ProcessMode | null;
  graph?: WorkflowGraph | null;
  validator?: WorkflowValidator | null;
  enabled: boolean;
  maxNodes: number;
  expectedVersion: number;
};

export const processKeys = {
  all: ["processes"] as const,
};

export const processesApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: ProcessDefinition[] }>("/api/processes", { signal }),
  create: (body: ProcessInput) =>
    request<ProcessDefinition>("/api/processes", { method: "POST", body }),
  update: (id: string, body: ProcessInput) =>
    request<ProcessDefinition>(`/api/processes/${segment(id)}`, {
      method: "PUT",
      body,
    }),
  approve: (id: string, expectedVersion: number) =>
    request<ProcessDefinition>(`/api/processes/${segment(id)}/approve`, {
      method: "POST",
      body: { expectedVersion },
    }),
};
