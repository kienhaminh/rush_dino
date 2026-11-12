import { request, segment } from "../../lib/http";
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
  runtime: (id: string) => ["agents", id, "runtime"] as const,
};
export const agentsApi = {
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
