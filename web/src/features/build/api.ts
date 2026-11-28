import type { BotTask } from "../board/api";
import type { ConversationUpdates, Run } from "../chat/api";
import { request, requestBlob, segment } from "@/lib/http";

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

export interface BuildRepo {
  id: string;
  name: string;
  path: string;
  defaultBranch: string;
  sourceUrl?: string | null;
  /** When the operator pinned it to the sidebar; absent when not pinned. */
  pinnedAt?: string | null;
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
  /** The session's own git worktree inside its project; absent when it works in place. */
  worktreePath?: string | null;
  conversationId: string;
  missionId: string;
  status: BuildSessionStatus;
  summary: string;
  taskCounts: BuildTaskCounts;
  /** When the operator pinned it to the sidebar; absent when not pinned. */
  pinnedAt?: string | null;
  activeRunId?: string | null;
  activeRunState?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface BuildSessionDisk {
  sessionId: string;
  worktreePath?: string | null;
  bytes: number;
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

/** Why the inspector has no changes or pull request to show. */
export type BuildGitUnavailableReason =
  | "no_branch"
  | "invalid_branch"
  | "no_folder"
  | "git_missing"
  | "git_failed"
  | "no_github_remote"
  | "gh_missing"
  | "gh_signed_out"
  | "gh_failed";

export interface BuildFileChange {
  path: string;
  /** `null` for a binary file. */
  added: number | null;
  deleted: number | null;
}

export type BuildChangesStatus =
  | { state: "unavailable"; reason: BuildGitUnavailableReason }
  | { state: "ready"; files: BuildFileChange[]; totalFiles: number };

export type BuildCheckResult =
  "passed" | "failed" | "pending" | "skipped" | "neutral" | "cancelled";

export interface BuildCheck {
  name: string;
  workflow?: string | null;
  result: BuildCheckResult;
  url?: string | null;
  startedAt?: string | null;
  completedAt?: string | null;
}

export interface BuildReview {
  author: string;
  state: "approved" | "changes_requested" | "commented" | "dismissed" | string;
  submittedAt?: string | null;
}

export interface BuildPullRequest {
  number: number;
  title: string;
  url?: string | null;
  state: "open" | "closed" | "merged" | string;
  isDraft: boolean;
  mergeable: "mergeable" | "conflicting" | "unknown" | string;
  mergeState: string;
  headBranch: string;
  baseBranch: string;
  checks: BuildCheck[];
  reviews: BuildReview[];
}

export type BuildPullRequestStatus =
  | { state: "unavailable"; reason: BuildGitUnavailableReason }
  | { state: "none" }
  | { state: "found"; pr: BuildPullRequest };

/** The session branch as git and `gh` see it (`GET /api/spaces/build/sessions/:id/git`). */
export interface BuildGitStatus {
  changes: BuildChangesStatus;
  pullRequest: BuildPullRequestStatus;
}

/** The project's files (`GET /api/spaces/build/sessions/:id/tree`). */
export interface BuildFileTree {
  /** `/`-separated paths relative to the project folder, sorted. */
  files: string[];
  truncated: boolean;
  /** `git` when `.gitignore` was honoured, `folder` when the folder was walked. */
  source: "git" | "folder";
}

export interface BuildFileContent {
  path: string;
  size: number;
  binary: boolean;
  truncated: boolean;
  content: string | null;
}

export interface BuildFileDiff {
  path: string;
  patch: string;
  truncated: boolean;
}

export type BackgroundProcessState = "running" | "exited" | "killed";

/** A background process a session's turns started (`GET /api/spaces/build/sessions/:id/processes`). */
export interface BackgroundProcess {
  id: string;
  name?: string | null;
  command: string;
  cwd: string;
  state: BackgroundProcessState;
  exitCode?: number | null;
  signal?: number | null;
  stopReason?: string | null;
  startedAt: string;
  endedAt?: string | null;
  owner?: { actor: string } | null;
}

export interface BackgroundProcessLine {
  seq: number;
  stream: "stdout" | "stderr";
  text: string;
}

/** One read of a process's kept output (`GET /api/background-processes/:id/logs`). */
export interface BackgroundProcessLogPage {
  process: BackgroundProcess;
  lines: BackgroundProcessLine[];
  /** Pass as `since` to read on from here. */
  next: number;
  dropped: number;
  truncated: boolean;
}

/** A local folder (`path`), or a GitHub repository (`url`) cloned into `cloneInto`. */
export interface CreateBuildRepoInput {
  path?: string;
  url?: string;
  cloneInto?: string;
  name?: string;
}

export interface FolderEntry {
  name: string;
  path: string;
  isGitRepo: boolean;
  selectable: boolean;
}

export interface FolderBrowseResult {
  currentPath: string;
  parentPath?: string | null;
  homePath?: string | null;
  canSelectCurrent: boolean;
  entries: FolderEntry[];
}

/** Whether `source` names a GitHub repository rather than a local folder. */
export function isGithubUrl(source: string): boolean {
  const trimmed = source.trim();
  return (
    trimmed.startsWith("https://github.com/") ||
    trimmed.startsWith("git@github.com:")
  );
}

export interface UpdateBuildRepoInput {
  name: string;
}

export interface CreateBuildSessionInput {
  title: string;
  repoId: string;
  initialMessage?: string;
}

export interface UpdateBuildSessionInput {
  title?: string;
  status?: BuildSessionStatus;
  summary?: string;
}

export interface SendBuildSessionMessageInput {
  message: string;
  steering?: {
    runId: string;
    requestId?: string;
  };
}

export interface SendBuildSessionMessageResponse {
  session: BuildSession;
  run: Run;
}

export interface BootstrapBuildTeamResponse {
  created: string[];
  existing: string[];
}

export const buildKeys = {
  all: ["spaces", "build"] as const,
  repos: () => ["spaces", "build", "repos"] as const,
  folders: (path?: string) =>
    ["spaces", "build", "folders", path ?? ""] as const,
  sessions: (filters?: { status?: string; repoId?: string }) =>
    ["spaces", "build", "sessions", filters ?? {}] as const,
  session: (id: string) => ["spaces", "build", "session", id] as const,
  /** Not under `session(id)`, so a chat refetch does not rerun `git` and `gh`. */
  sessionGit: (id: string) => ["spaces", "build", "git", id] as const,
  tree: (id: string) => ["spaces", "build", "tree", id] as const,
  file: (id: string, path: string) =>
    ["spaces", "build", "file", id, path] as const,
  diff: (id: string, path: string) =>
    ["spaces", "build", "diff", id, path] as const,
  processes: (id: string) => ["spaces", "build", "processes", id] as const,
  raw: (id: string, path: string) =>
    ["spaces", "build", "raw", id, path] as const,
  conversation: (conversationId: string) =>
    ["conversations", conversationId, "updates"] as const,
};

export const buildApi = {
  listRepos(): Promise<{ items: BuildRepo[] }> {
    return request("/api/spaces/build/repos");
  },

  browseFolders(
    path?: string,
    signal?: AbortSignal,
  ): Promise<FolderBrowseResult> {
    const query = path ? `?path=${encodeURIComponent(path)}` : "";
    return request(`/api/spaces/build/folders${query}`, { signal });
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

  getSessionGit(id: string): Promise<BuildGitStatus> {
    return request(`/api/spaces/build/sessions/${segment(id)}/git`);
  },

  getTree(id: string): Promise<BuildFileTree> {
    return request(`/api/spaces/build/sessions/${segment(id)}/tree`);
  },

  getFile(id: string, path: string): Promise<BuildFileContent> {
    const query = new URLSearchParams({ path });
    return request(`/api/spaces/build/sessions/${segment(id)}/file?${query}`);
  },

  getDiff(id: string, path: string): Promise<BuildFileDiff> {
    const query = new URLSearchParams({ path });
    return request(`/api/spaces/build/sessions/${segment(id)}/diff?${query}`);
  },

  /** One project image; the server serves raster images only. */
  getRawImage(id: string, path: string, signal?: AbortSignal): Promise<Blob> {
    const query = new URLSearchParams({ path });
    return requestBlob(
      `/api/spaces/build/sessions/${segment(id)}/raw?${query}`,
      { signal },
    );
  },

  listProcesses(id: string): Promise<{ items: BackgroundProcess[] }> {
    return request(`/api/spaces/build/sessions/${segment(id)}/processes`);
  },

  getProcessLogs(
    processId: string,
    since?: number,
  ): Promise<BackgroundProcessLogPage> {
    const query = new URLSearchParams(
      since === undefined ? { tail: "500" } : { since: String(since) },
    );
    return request(
      `/api/background-processes/${segment(processId)}/logs?${query}`,
    );
  },

  stopProcess(processId: string): Promise<BackgroundProcess> {
    return request(`/api/background-processes/${segment(processId)}/stop`, {
      method: "POST",
    });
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

  /** Confirms the operator checked the project's `.git` after a session worked in it directly. */
  pinRepo(id: string, pinned: boolean): Promise<BuildRepo> {
    return request(`/api/spaces/build/repos/${segment(id)}/pin`, {
      method: "PUT",
      body: { pinned },
    });
  },

  pinSession(id: string, pinned: boolean): Promise<BuildSession> {
    return request(`/api/spaces/build/sessions/${segment(id)}/pin`, {
      method: "PUT",
      body: { pinned },
    });
  },

  reviewRepo(id: string): Promise<{ reviewed: boolean; id: string }> {
    return request(`/api/spaces/build/repos/${segment(id)}/reviewed`, {
      method: "POST",
    });
  },

  sessionDisk(id: string): Promise<BuildSessionDisk> {
    return request(`/api/spaces/build/sessions/${segment(id)}/disk`);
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
