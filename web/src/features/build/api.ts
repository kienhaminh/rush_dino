import type { BotTask } from "../board/api";
import type { ConversationUpdates, Run } from "../chat/api";
import { request, segment } from "@/lib/http";

export type BuildExecutionMode = "auto_run" | "confirm_plan";
export type BuildDispatchMode = "main_coordinator" | "assigned_bots";

export type BuildSessionStatus =
  | "intake"
  | "analyzing"
  | "planning"
  | "building"
  | "reviewing"
  | "waiting_user"
  | "done"
  | "blocked";

export interface BuildTaskCounts {
  total: number;
  backlog: number;
  inProgress: number;
  review: number;
  blocked: number;
  done: number;
}

export interface BuildProjectAssignment {
  id: string;
  repoId: string;
  agentId: string;
  roleLabel: string;
  responsibilities: string;
  fileScope: string;
  autoRead: boolean;
  priority: number;
  createdAt: string;
  updatedAt: string;
}

export interface BuildProjectAssignmentInput {
  agentId: string;
  roleLabel: string;
  responsibilities: string;
  fileScope: string;
  autoRead: boolean;
  priority: number;
}

export interface BuildRepo {
  id: string;
  name: string;
  path: string;
  defaultBranch: string;
  description: string;
  instructions: string;
  defaultDispatchMode: BuildDispatchMode;
  defaultExecutionMode: BuildExecutionMode;
  assignments: BuildProjectAssignment[];
  sessionCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface BuildSession {
  id: string;
  title: string;
  repoId?: string | null;
  projectName?: string | null;
  repoPath: string;
  baseBranch: string;
  branchName?: string | null;
  conversationId: string;
  missionId: string;
  mode: BuildExecutionMode;
  dispatchMode: BuildDispatchMode;
  status: BuildSessionStatus;
  summary: string;
  taskCounts: BuildTaskCounts;
  activeRunId?: string | null;
  activeRunState?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface BuildAgentMessage {
  id: string;
  from_agent: string;
  to_agent: string;
  content: string;
  created_at: string;
  state: string;
  kind: string;
  expected_proof?: string | null;
  boundaries?: string | null;
  reply_to_message_id?: string | null;
}

export interface BuildSessionDetail {
  session: BuildSession;
  project?: BuildRepo | null;
  tasks: BotTask[];
  teamMessages: BuildAgentMessage[];
}

export interface CreateBuildRepoInput {
  path: string;
  name?: string;
  description?: string;
  instructions?: string;
  defaultDispatchMode?: BuildDispatchMode;
  defaultExecutionMode?: BuildExecutionMode;
}

export interface UpdateBuildRepoInput {
  name?: string;
  description?: string;
  instructions?: string;
  defaultDispatchMode?: BuildDispatchMode;
  defaultExecutionMode?: BuildExecutionMode;
}

export interface CreateBuildSessionInput {
  title: string;
  repoId?: string;
  repoPath?: string;
  mode?: BuildExecutionMode;
  dispatchMode?: BuildDispatchMode;
  initialMessage?: string;
  targetAgents?: string[];
}

export interface UpdateBuildSessionInput {
  title?: string;
  mode?: BuildExecutionMode;
  dispatchMode?: BuildDispatchMode;
  status?: BuildSessionStatus;
  summary?: string;
}

export interface SendBuildSessionMessageInput {
  message: string;
  mode?: BuildExecutionMode;
  dispatchMode?: BuildDispatchMode;
  targetAgents?: string[];
  steering?: {
    runId: string;
    requestId?: string;
  };
}

export interface DispatchedBuildBot {
  agentId: string;
  roleLabel: string;
  messageId: string;
  taskId: string;
}

export interface SendBuildSessionMessageResponse {
  session: BuildSession;
  run?: Run | null;
  dispatched?: DispatchedBuildBot[];
  effectiveDispatchMode?: BuildDispatchMode;
  fallbackReason?: string | null;
}

export interface BootstrapBuildTeamResponse {
  created: string[];
  existing: string[];
}

export const buildKeys = {
  all: ["spaces", "build"] as const,
  repos: () => ["spaces", "build", "repos"] as const,
  sessions: (filters?: { status?: string; repoId?: string }) =>
    ["spaces", "build", "sessions", filters ?? {}] as const,
  session: (id: string) => ["spaces", "build", "session", id] as const,
  conversation: (conversationId: string) =>
    ["conversations", conversationId, "updates"] as const,
};

export const buildApi = {
  listRepos(): Promise<{ items: BuildRepo[] }> {
    return request("/api/spaces/build/repos");
  },

  createRepo(input: CreateBuildRepoInput): Promise<BuildRepo> {
    return request("/api/spaces/build/repos", {
      method: "POST",
      body: input,
    });
  },

  updateRepo(id: string, input: UpdateBuildRepoInput): Promise<BuildRepo> {
    return request(`/api/spaces/build/repos/${segment(id)}`, {
      method: "PATCH",
      body: input,
    });
  },

  deleteRepo(id: string): Promise<{ deleted: boolean; id: string }> {
    return request(`/api/spaces/build/repos/${segment(id)}`, {
      method: "DELETE",
    });
  },

  listProjectAssignments(
    repoId: string,
  ): Promise<{ repoId: string; items: BuildProjectAssignment[] }> {
    return request(`/api/spaces/build/repos/${segment(repoId)}/assignments`);
  },

  replaceProjectAssignments(
    repoId: string,
    assignments: BuildProjectAssignmentInput[],
  ): Promise<{ repoId: string; items: BuildProjectAssignment[] }> {
    return request(`/api/spaces/build/repos/${segment(repoId)}/assignments`, {
      method: "PUT",
      body: { assignments },
    });
  },

  listSessions(filters?: {
    status?: string;
    repoId?: string;
  }): Promise<{ items: BuildSession[] }> {
    const params = new URLSearchParams();
    if (filters?.status) {
      params.set("status", filters.status);
    }
    if (filters?.repoId) {
      params.set("repoId", filters.repoId);
    }
    const query = params.toString();
    return request(`/api/spaces/build/sessions${query ? `?${query}` : ""}`);
  },

  createSession(input: CreateBuildSessionInput): Promise<BuildSession> {
    return request("/api/spaces/build/sessions", {
      method: "POST",
      body: input,
    });
  },

  getSession(id: string): Promise<BuildSessionDetail> {
    return request(`/api/spaces/build/sessions/${segment(id)}`);
  },

  updateSession(
    id: string,
    input: UpdateBuildSessionInput,
  ): Promise<BuildSession> {
    return request(`/api/spaces/build/sessions/${segment(id)}`, {
      method: "PATCH",
      body: input,
    });
  },

  sendMessage(
    id: string,
    input: SendBuildSessionMessageInput,
  ): Promise<SendBuildSessionMessageResponse> {
    return request(`/api/spaces/build/sessions/${segment(id)}/messages`, {
      method: "POST",
      body: input,
    });
  },

  deleteSession(id: string): Promise<{ deleted: boolean; id: string }> {
    return request(`/api/spaces/build/sessions/${segment(id)}`, {
      method: "DELETE",
    });
  },

  bootstrapTeam(): Promise<BootstrapBuildTeamResponse> {
    return request("/api/spaces/build/bootstrap-team", {
      method: "POST",
      body: {},
    });
  },

  listConversationUpdates(
    conversationId: string,
    cursor?: string,
  ): Promise<ConversationUpdates> {
    const query = cursor ? `?cursor=${segment(cursor)}` : "";
    return request(
      `/api/conversations/${segment(conversationId)}/updates${query}`,
    );
  },
};
