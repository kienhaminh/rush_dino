import { ApiError, request, segment } from "../../lib/http";
export type Agent = {
  id: string;
  name: string;
  description: string;
  emoji: string;
  workspace: string;
  tools?: string | null;
  claimTags?: string | null;
  resolvedModel?: string;
  modelTier?: string;
  projectName?: string | null;
  projectAssignments?: {
    projectId: string;
    projectName: string;
    role: string;
  }[];
  teamRole?: string | null;
  pausedReason?: string | null;
};
export function agentProjectLabel(agent: Agent) {
  const names = [
    ...new Set(
      agent.projectAssignments?.map((assignment) => assignment.projectName) ??
        [],
    ),
  ];
  return names.length ? names.join(", ") : agent.projectName?.trim();
}

const starterRoleById: Record<string, string> = {
  rex: "PM",
  ankylo: "Code",
  bronto: "Planning",
  parasaur: "Writing",
  stego: "Research",
  triceratops: "Review",
};

export function agentRoleTags(agent: Agent) {
  const tags = agent.claimTags
    ?.split(",")
    .map((tag) => tag.trim())
    .filter(Boolean);
  return tags?.length
    ? tags
    : starterRoleById[agent.id]
      ? [starterRoleById[agent.id]]
      : [];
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
  create: boolean;
};
export const agentKeys = {
  all: ["agents"] as const,
  avatar: (id: string) => ["agents", id, "avatar"] as const,
  runtime: (id: string) => ["agents", id, "runtime"] as const,
};
export const agentsApi = {
  avatar: async (id: string, signal?: AbortSignal) => {
    try {
      const data = await request<Record<string, unknown>>(
        `/api/agents/${segment(id)}/avatar.lottie.json`,
        { signal },
      );
      if (
        !data ||
        !Array.isArray(data.layers) ||
        typeof data.w !== "number" ||
        typeof data.h !== "number"
      )
        throw new Error("Invalid agent avatar");
      return data;
    } catch (error) {
      if (error instanceof ApiError && error.status === 404) return null;
      throw error;
    }
  },
  list: (signal?: AbortSignal) =>
    request<{ items: Agent[] }>("/api/agents", { signal }),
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
    request(`/api/agents/${segment(id)}/resume`, { method: "POST" }),
};
