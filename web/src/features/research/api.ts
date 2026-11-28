import type { ConversationUpdates, Run } from "../chat/api";
import type { BuildAgentMessage } from "@/components/spaces/BuildMissionFeed";
import { request, segment } from "@/lib/http";

export type ExperimentStatus =
  "planned" | "running" | "done" | "failed" | "frozen";

export type RunStatus =
  "queued" | "running" | "done" | "failed" | "oom" | "cancelled";

export interface ResearchProject {
  id: string;
  name: string;
  path: string;
  defaultBranch: string;
  primaryMetric: string;
  experimentCount: number;
  liveRunCount: number;
  paperCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface ResearchExperiment {
  id: string;
  projectId: string;
  parentId?: string | null;
  title: string;
  hypothesis: string;
  command: string;
  baseBranch: string;
  branchName?: string | null;
  conversationId: string;
  missionId: string;
  status: ExperimentStatus;
  summary: string;
  metrics: Record<string, number>;
  runCount: number;
  activeRunId?: string | null;
  activeRunState?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface ResearchRun {
  id: string;
  experimentId: string;
  label: string;
  backend: string;
  status: RunStatus;
  sessionsDone: number;
  sessionsTotal?: number | null;
  metrics: Record<string, number>;
  series: number[];
  createdAt: string;
  updatedAt: string;
  finishedAt?: string | null;
}

export interface ResearchPaper {
  id: string;
  projectId: string;
  experimentId?: string | null;
  title: string;
  source: string;
  url?: string | null;
  quote: string;
  createdAt: string;
}

export interface ResearchProjectDetail {
  project: ResearchProject;
  experiments: ResearchExperiment[];
  runs: ResearchRun[];
  papers: ResearchPaper[];
}

export interface ResearchExperimentDetail {
  experiment: ResearchExperiment;
  project: ResearchProject;
  parent?: ResearchExperiment | null;
  runs: ResearchRun[];
  papers: ResearchPaper[];
  teamMessages: BuildAgentMessage[];
}

export interface CreateResearchExperimentInput {
  projectId: string;
  title: string;
  parentId?: string;
  hypothesis?: string;
  command?: string;
  initialMessage?: string;
}

export interface SendResearchMessageInput {
  message: string;
  steering?: { runId: string; requestId?: string };
}

export const researchKeys = {
  all: ["spaces", "research"] as const,
  projects: () => ["spaces", "research", "projects"] as const,
  project: (id: string) => ["spaces", "research", "project", id] as const,
  experiment: (id: string) => ["spaces", "research", "experiment", id] as const,
  conversation: (conversationId: string) =>
    ["conversations", conversationId, "updates"] as const,
};

export const researchApi = {
  listProjects(): Promise<{ items: ResearchProject[] }> {
    return request("/api/spaces/research/projects");
  },

  createProject(input: {
    path: string;
    name?: string;
  }): Promise<ResearchProject> {
    return request("/api/spaces/research/projects", {
      method: "POST",
      body: input,
    });
  },

  getProject(id: string): Promise<ResearchProjectDetail> {
    return request(`/api/spaces/research/projects/${segment(id)}`);
  },

  getExperiment(id: string): Promise<ResearchExperimentDetail> {
    return request(`/api/spaces/research/experiments/${segment(id)}`);
  },

  createExperiment(
    input: CreateResearchExperimentInput,
  ): Promise<ResearchExperiment> {
    return request("/api/spaces/research/experiments", {
      method: "POST",
      body: input,
    });
  },

  sendMessage(
    id: string,
    input: SendResearchMessageInput,
  ): Promise<{ experiment: ResearchExperiment; run: Run }> {
    return request(`/api/spaces/research/experiments/${segment(id)}/messages`, {
      method: "POST",
      body: input,
    });
  },

  listConversationUpdates(
    conversationId: string,
  ): Promise<ConversationUpdates> {
    return request(`/api/conversations/${segment(conversationId)}/updates`);
  },
};
