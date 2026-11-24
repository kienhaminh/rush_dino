import { request, segment } from "../../lib/http";

export type AgentMood =
  | "idle"
  | "focused"
  | "researching"
  | "collaborating"
  | "waiting_approval"
  | "blocked";

export type OversightLevel = "hand_over" | "review" | "approve";

export type Agent = {
  id: string;
  name: string;
  description: string;
  emoji: string;
  workspace: string;
  tools?: string | null;
  inboxEnabled?: boolean;
  dataCapable?: boolean;
  claimTags?: string | null;
  temperament?: string | null;
  owns?: string | null;
  antiJobs?: string | null;
  oversight?: OversightLevel | string | null;
  proofRequirements?: string | null;
  resolvedModel?: string;
  modelTier?: string;
  teamRole?: string | null;
  spaceOwner?: string | null;
  mood?: AgentMood;
  activeTask?: string | null;
  pendingInboxCount?: number;
  pausedReason?: string | null;
};

export function agentRoleTags(agent: Agent) {
  const tags = agent.claimTags
    ?.split(",")
    .map((tag) => tag.trim())
    .filter(Boolean);
  return tags ?? [];
}

const OVERSIGHT_LABELS: Record<OversightLevel, string> = {
  hand_over: "Hand over",
  review: "Review",
  approve: "Approve",
};

export function oversightLabel(
  oversight: OversightLevel | string | null | undefined,
): string {
  if (!oversight) return "Review";
  return OVERSIGHT_LABELS[oversight as OversightLevel] ?? oversight;
}

export type AgentFile = {
  name: string;
  content: string;
  path: string;
  missing: boolean;
};

export type AgentRuntime = {
  files: AgentFile[];
  skills: { name: string; description: string }[];
  toolSections: {
    id: string;
    label: string;
    tools: {
      id: string;
      label: string;
      description: string;
      enabled: boolean;
    }[];
  }[];
};

export type AgentInput = {
  name: string;
  description: string;
  systemPrompt: string;
  modelTier?: string;
  temperament?: string;
  owns?: string;
  antiJobs?: string;
  oversight?: OversightLevel;
  proofRequirements?: string;
  create: boolean;
};

export type StarterCatalogItem = {
  id: string;
  name: string;
  emoji: string;
  description: string;
  tools: string;
  modelTier: string;
  temperament: string;
  claimTags: string;
  owns: string;
  antiJobs: string;
  oversight: OversightLevel;
  proofRequirements: string;
  inboxEnabled: boolean;
  installed: boolean;
};

export type AgentLoop = {
  id: string;
  agentId: string;
  name: string;
  prompt: string;
  intervalSecs?: number | null;
  cronExpr?: string | null;
  enabled: boolean;
  modelTier?: string | null;
  nextRunAt?: string | null;
  lastRunAt?: string | null;
  lastMessageId?: string | null;
  lastStatus?: string | null;
  lastError?: string | null;
  createdAt: string;
  updatedAt: string;
};

export type CreateAgentLoopInput = {
  agentId: string;
  name: string;
  prompt: string;
  intervalSecs?: number;
  cronExpr?: string;
  enabled?: boolean;
  modelTier?: string;
};

export type UpdateAgentLoopInput = {
  name?: string;
  prompt?: string;
  intervalSecs?: number | null;
  cronExpr?: string | null;
  enabled?: boolean;
  modelTier?: string | null;
};

export const agentKeys = {
  all: ["agents"] as const,
  catalog: ["agents", "catalog"] as const,
  runtime: (id: string) => ["agents", id, "runtime"] as const,
  loops: (agentId?: string) =>
    agentId ? (["agent-loops", agentId] as const) : (["agent-loops"] as const),
};

export const agentsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: Agent[] }>("/api/agents", { signal }),
  catalog: (signal?: AbortSignal) =>
    request<{ items: StarterCatalogItem[] }>("/api/agents/catalog", { signal }),
  installStarter: (id: string) =>
    request<Agent>(`/api/agents/catalog/${segment(id)}/install`, {
      method: "POST",
    }),
  runtime: (id: string, signal?: AbortSignal) =>
    request<AgentRuntime>(`/api/agents/${segment(id)}/runtime`, { signal }),
  create: (body: AgentInput) =>
    request<Agent>("/api/agents", { method: "POST", body }),
  saveFile: (id: string, name: string, content: string) =>
    request(`/api/agents/${segment(id)}/files/${segment(name)}`, {
      method: "PATCH",
      body: { content },
    }),
  resume: (id: string) =>
    request<Agent>(`/api/agents/${segment(id)}/resume`, { method: "POST" }),
  listLoops: (agentId?: string, signal?: AbortSignal) => {
    const query = agentId
      ? `?agentId=${encodeURIComponent(agentId)}`
      : "";
    return request<{ items: AgentLoop[] }>(`/api/agent-loops${query}`, {
      signal,
    });
  },
  createLoop: (body: CreateAgentLoopInput) =>
    request<AgentLoop>("/api/agent-loops", { method: "POST", body }),
  updateLoop: (id: string, body: UpdateAgentLoopInput) =>
    request<AgentLoop>(`/api/agent-loops/${segment(id)}`, {
      method: "PATCH",
      body,
    }),
  deleteLoop: (id: string) =>
    request<{ deleted: boolean; id: string }>(
      `/api/agent-loops/${segment(id)}`,
      { method: "DELETE" },
    ),
  runLoop: (id: string) =>
    request<{ loop: AgentLoop }>(`/api/agent-loops/${segment(id)}/run`, {
      method: "POST",
    }),
};
