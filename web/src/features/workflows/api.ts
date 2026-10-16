import { request, segment } from "../../lib/http";

export type WorkflowSummary = {
  projectId?: string | null;
  agentIds?: string[];
  nodeCount?: number;
  taskEditable?: boolean;
  workflowId: string;
  objective: string;
  state: string;
  reason: string;
  workflowVersion: number;
  revisionId: string;
  createdAt: string;
  updatedAt: string;
};

export type WorkflowNode = {
  id: string;
  capability: "agent" | "agent_session" | "function" | "script";
  agentId?: string | null;
  instructions: string;
  dependsOn: string[];
  inputs: string[];
  outputs: string[];
  timeoutSeconds: number;
  maxAttempts: number;
  covers: string[];
  function?: string | null;
  script?: WorkflowScript | null;
  validator?: WorkflowValidator | null;
  inputSchema?: unknown;
  outputSchema?: unknown;
  arguments: unknown;
};

export type WorkflowScript = {
  source: string;
};

export type WorkflowValidator = {
  source: string;
  criteria: string[];
};

export type NodeValidationReport = {
  passed: boolean;
  summary: string;
  criteria: {
    criterion: string;
    passed: boolean;
    evidence: { nodeId: string; quote: string }[];
  }[];
};

export type WorkflowGraph = {
  schemaVersion: number;
  objective: string;
  criteria: string[];
  nodes: WorkflowNode[];
  maxConcurrency: number;
  specs?: { slug: string; revision: number; outOfScope?: string[] }[];
  input: unknown;
  inputSchema?: unknown;
  edges: {
    from: string;
    to: string;
    mappings: { fromPointer: string; toPointer: string }[];
  }[];
  validator?: WorkflowValidator | null;
};

export type WorkflowAttempt = {
  attemptId: string;
  revisionId: string;
  nodeId: string;
  ordinal: number;
  status: string;
  input: unknown;
  output: string | null;
  error: string | null;
  outputDigest: string | null;
  startedAt: string;
  completedAt: string | null;
  traceId: string;
  nodeValidation?: NodeValidationReport | null;
  scriptExecutionId?: string | null;
  scriptExecutions?: {
    stage: string;
    executionId: string;
    commandTaskId?: string | null;
    state?: string;
  }[];
};

export type WorkflowDetail = WorkflowSummary & {
  projectId: string | null;
  eventCursor: number;
  conversationId: string | null;
  deadlineAt: string;
  pausedAt: string | null;
  /** USD its priced model calls have used, or still hold while in flight. */
  spentUsd?: number;
  graph: WorkflowGraph;
  sourceGraph?: WorkflowGraph;
  verificationMethod: string;
  attempts: WorkflowAttempt[];
  traceId: string | null;
  availableActions: string[];
  uiTarget: string;
};

export const workflowKeys = {
  all: ["workflows"] as const,
  detail: (id: string) => ["workflows", id] as const,
};

export const workflowsApi = {
  tasks: (
    filters: { projectId: string; agentId: string },
    signal?: AbortSignal,
  ) => {
    const query = new URLSearchParams();
    if (filters.projectId) query.set("projectId", filters.projectId);
    if (filters.agentId) query.set("agentId", filters.agentId);
    return request<{ items: WorkflowSummary[] }>(`/api/workflows?${query}`, {
      signal,
    });
  },
  create: (body: {
    commandId: string;
    expectedVersion: number;
    projectId: string;
    graph: WorkflowGraph;
  }) =>
    request<{ workflowId: string }>("/api/workflows", { method: "POST", body }),
  list: (signal?: AbortSignal) =>
    request<{ items: WorkflowSummary[] }>("/api/workflows", { signal }),
  get: (id: string, signal?: AbortSignal) =>
    request<WorkflowDetail>(`/api/workflows/${segment(id)}`, { signal }).then(
      normalizeWorkflow,
    ),
  remove: (id: string, expectedVersion: number) =>
    request<void>(`/api/workflows/${segment(id)}`, {
      method: "DELETE",
      body: { expectedVersion },
    }),
  command: (
    id: string,
    body: {
      action: string;
      commandId: string;
      expectedVersion: number;
      graph?: WorkflowGraph;
    },
  ) =>
    request<{
      workflowId: string;
      state: string;
      workflowVersion: number;
      replayed: boolean;
    }>(`/api/workflows/${segment(id)}/commands`, {
      method: "POST",
      body,
    }),
  templatesList: (projectId?: string, signal?: AbortSignal) => {
    const query = projectId
      ? `?projectId=${encodeURIComponent(projectId)}`
      : "";
    return request<{ items: WorkflowTemplateSummary[] }>(
      `/api/workflow-templates${query}`,
      { signal },
    );
  },
  templateCommand: (body: Record<string, unknown>) =>
    request<Record<string, unknown>>("/api/workflow-templates/commands", {
      method: "POST",
      body,
    }),
};

function normalizeWorkflow(detail: WorkflowDetail): WorkflowDetail {
  const graph = detail.graph;
  const nodes = (graph.nodes ?? []).map((node) => ({
    ...node,
    dependsOn: node.dependsOn ?? [],
    inputs: node.inputs ?? [],
    outputs: node.outputs ?? [],
    covers: node.covers ?? [],
    arguments: node.arguments ?? {},
    instructions: node.instructions ?? "",
  }));
  const edges =
    graph.edges ??
    nodes.flatMap((node) => {
      const predecessors = node.dependsOn.length ? node.dependsOn : ["__input"];
      return predecessors.map((from) => ({ from, to: node.id, mappings: [] }));
    });
  return {
    ...detail,
    attempts: detail.attempts ?? [],
    availableActions: detail.availableActions ?? [],
    graph: {
      ...graph,
      nodes,
      criteria: graph.criteria ?? [],
      input: graph.input ?? {},
      specs: graph.specs ?? [],
      edges,
    },
    sourceGraph: graph,
  };
}

export type WorkflowTemplateSummary = {
  templateId: string;
  name: string;
  version: number;
  createdAt: string;
  updatedAt: string;
};

export type WorkflowTemplateDetail = WorkflowTemplateSummary & {
  currentVersion: number;
  graph: WorkflowGraph;
  inputSchema: unknown;
};
