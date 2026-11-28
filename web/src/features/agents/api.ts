import { request, segment } from "@/lib/http";
import type { BotAvatarSpec } from "./botAvatarData";

export type { BotAvatarSpec };

export type BotEffort =
  | "off"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max"
  | "adaptive";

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
  systemPrompt?: string;
  rules?: string | null;
  emoji: string;
  color?: string | null;
  avatar?: BotAvatarSpec | null;
  workspace: string;
  tools?: string | null;
  skills?: string | null;
  inboxEnabled?: boolean;
  dataCapable?: boolean;
  claimTags?: string | null;
  temperament?: string | null;
  owns?: string | null;
  antiJobs?: string | null;
  oversight?: OversightLevel | string | null;
  proofRequirements?: string | null;
  profileId?: string | null;
  model?: string | null;
  resolvedModel?: string;
  modelTier?: string;
  effort?: BotEffort | string | null;
  teamRole?: string | null;
  spaceOwner?: string | null;
  mood?: AgentMood;
  activeTask?: string | null;
  pendingInboxCount?: number;
  pendingApprovalCount?: number;
  lastCompletedAt?: string | null;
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
  displayName?: string;
  description?: string;
  systemPrompt?: string;
  rules?: string;
  skills?: string;
  color?: string;
  avatar?: BotAvatarSpec;
  profileId?: string;
  model?: string;
  modelTier?: string;
  effort?: string;
  temperament?: string;
  owns?: string;
  antiJobs?: string;
  oversight?: OversightLevel;
  proofRequirements?: string;
  create: boolean;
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
  timezone?: string | null;
  quietIfEmpty?: boolean;
  nextRunAt?: string | null;
  lastRunAt?: string | null;
  lastMessageId?: string | null;
  lastStatus?: string | null;
  lastError?: string | null;
  createdAt: string;
  updatedAt: string;
};

export type AgentLoopRun = {
  id: string;
  loopId: string;
  agentId: string;
  messageId?: string | null;
  status: string;
  summary?: string | null;
  error?: string | null;
  startedAt: string;
  finishedAt?: string | null;
};

export type CreateAgentLoopInput = {
  agentId: string;
  name: string;
  prompt: string;
  intervalSecs?: number;
  cronExpr?: string;
  enabled?: boolean;
  modelTier?: string;
  timezone?: string;
  quietIfEmpty?: boolean;
};

export type UpdateAgentLoopInput = {
  name?: string;
  prompt?: string;
  intervalSecs?: number | null;
  cronExpr?: string | null;
  enabled?: boolean;
  modelTier?: string | null;
  timezone?: string | null;
  quietIfEmpty?: boolean;
};

export type SeatNoteVersion = {
  version: number;
  text: string;
  source: "operator" | "dreamer" | "import" | "undo";
  createdAt: string;
};

export type AgentMemory = {
  agentId: string;
  content: string;
  /** Every saved version, newest first. */
  versions: SeatNoteVersion[];
};

export type BotTelegramStatus = {
  agentId: string;
  connected: boolean;
  state: "disconnected" | "pairing" | "connected" | "error";
  botUsername?: string | null;
  botDisplayName?: string | null;
  paired: boolean;
  allowedChatId?: number | null;
  allowedUsername?: string | null;
  pairingCode?: string | null;
  pairingExpiresAt?: string | null;
  lastError?: string | null;
  lastConnectedAt?: string | null;
  tokenConfigured: boolean;
};

export const agentKeys = {
  all: ["agents"] as const,
  main: ["agents", "main"] as const,
  runtime: (id: string) => ["agents", id, "runtime"] as const,
  memory: (id: string) => ["agents", id, "memory"] as const,
  telegram: (id: string) => ["agents", id, "telegram"] as const,
  loops: (agentId?: string) =>
    agentId ? (["agent-loops", agentId] as const) : (["agent-loops"] as const),
};

export const agentsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: Agent[] }>("/api/agents", { signal }),
  getMain: (signal?: AbortSignal) =>
    request<Agent>("/api/agents/main", { signal }),
  runtime: (id: string, signal?: AbortSignal) =>
    request<AgentRuntime>(`/api/agents/${segment(id)}/runtime`, { signal }),
  getMemory: (id: string, signal?: AbortSignal) =>
    request<AgentMemory>(`/api/agents/${segment(id)}/memory`, { signal }),
  saveMemory: (id: string, content: string) =>
    request<AgentMemory>(`/api/agents/${segment(id)}/memory`, {
      method: "PUT",
      body: { content },
    }),
  undoMemory: (id: string) =>
    request<AgentMemory>(`/api/agents/${segment(id)}/memory/undo`, {
      method: "POST",
    }),
  create: (body: AgentInput) =>
    request<Agent>("/api/agents", { method: "POST", body }),
  persist: (body: AgentInput) =>
    request<Agent>("/api/agents", { method: "POST", body }),
  delete: (id: string) =>
    request<{ deleted: boolean; id: string }>(`/api/agents/${segment(id)}`, {
      method: "DELETE",
    }),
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
  listLoopRuns: (id: string, limit = 20, signal?: AbortSignal) =>
    request<{ items: AgentLoopRun[] }>(
      `/api/agent-loops/${segment(id)}/runs?limit=${limit}`,
      { signal },
    ),
  getTelegram: (id: string, signal?: AbortSignal) =>
    request<BotTelegramStatus>(`/api/agents/${segment(id)}/telegram`, {
      signal,
    }),
  connectTelegram: (id: string, botToken?: string) =>
    request<BotTelegramStatus>(`/api/agents/${segment(id)}/telegram`, {
      method: "PUT",
      body: botToken ? { botToken } : {},
    }),
  regenerateTelegramPairing: (id: string) =>
    request<BotTelegramStatus>(`/api/agents/${segment(id)}/telegram/pair`, {
      method: "POST",
    }),
  disconnectTelegram: (id: string) =>
    request<BotTelegramStatus>(`/api/agents/${segment(id)}/telegram`, {
      method: "DELETE",
    }),
};
