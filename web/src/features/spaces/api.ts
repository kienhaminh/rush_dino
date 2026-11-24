import { request, segment } from "../../lib/http";

export type SpaceScreen = {
  id: string;
  label: string;
  route: string;
  icon: string;
};

export type SpaceView = {
  id: string;
  description: string;
  installed: boolean;
  enabled: boolean;
  screens: SpaceScreen[];
  error: string | null;
};

export type CodingRepo = {
  id: string;
  name: string;
  path: string;
  defaultBranch: string;
  description: string;
  createdAt: string;
  updatedAt: string;
};

export type CodingWorkItem = {
  id: string;
  repoId: string;
  title: string;
  description: string;
  status: string;
  priority: string;
  assignedAgent: string | null;
  branchName: string | null;
  proofSummary: string | null;
  createdAt: string;
  updatedAt: string;
};

export type CodingRun = {
  id: string;
  workItemId: string;
  agentId: string;
  status: string;
  summary: string;
  verificationOutput: string;
  startedAt: string;
  finishedAt: string | null;
};

export const spaceKeys = {
  all: ["spaces"] as const,
  query: (id: string, tool: string) => ["spaces", id, "query", tool] as const,
};

export const spacesApi = {
  list: (signal?: AbortSignal) =>
    request<SpaceView[]>("/api/spaces", { signal }),
  toggle: (id: string, enabled?: boolean) =>
    request<SpaceView>(`/api/spaces/${segment(id)}/toggle`, {
      method: "POST",
      body: enabled === undefined ? {} : { enabled },
    }),
  uninstall: (id: string) =>
    request<{ id: string; backup: string }>(
      `/api/spaces/${segment(id)}/uninstall`,
      {
        method: "POST",
        body: {},
      },
    ),
  query: <T>(
    id: string,
    tool: string,
    args: Record<string, unknown> = {},
    signal?: AbortSignal,
  ) =>
    request<T>(`/api/spaces/${segment(id)}/query`, {
      method: "POST",
      body: { tool, args },
      signal,
    }),
};
