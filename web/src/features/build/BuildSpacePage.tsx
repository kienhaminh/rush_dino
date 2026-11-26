import { useEffect, useMemo, useState, type KeyboardEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  Bot,
  FolderGit2,
  GitBranch,
  Layers,
  Plus,
  Send,
  Sparkles,
  Wrench,
} from "lucide-react";
import { AsyncContent, EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { PageHeading } from "@/components/PageHeading";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Textarea } from "@/components/ui/textarea";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest, Message } from "@/features/chat/api";
import { watchConversationChanges } from "@/features/chat/conversationEvents";
import { MarkdownContent } from "@/features/chat/MarkdownContent";
import { MascotAvatar } from "@/features/chat/MascotAvatar";
import { QuestionForm } from "@/features/chat/QuestionForm";
import { spaceKeys, spacesApi, type SpaceView } from "@/features/spaces/api";
import { cn } from "@/lib/utils";
import {
  buildApi,
  buildKeys,
  type BuildAgentMessage,
  type BuildExecutionMode,
  type BuildSession,
  type BuildSessionStatus,
} from "./api";
import "./BuildSpacePage.css";

type TimelineEntry =
  | {
      kind: "chat";
      id: string;
      createdAt: string;
      message: Message;
    }
  | {
      kind: "peer";
      id: string;
      createdAt: string;
      message: BuildAgentMessage;
    };

function statusLabel(status: BuildSessionStatus): string {
  switch (status) {
    case "intake":
      return "Intake";
    case "analyzing":
      return "Analyzing";
    case "planning":
      return "Planning";
    case "building":
      return "Building";
    case "reviewing":
      return "Reviewing";
    case "waiting_user":
      return "Waiting on you";
    case "done":
      return "Done";
    case "blocked":
      return "Blocked";
  }
}

function statusBadgeVariant(
  status: BuildSessionStatus,
): "default" | "secondary" | "destructive" | "outline" {
  switch (status) {
    case "done":
      return "default";
    case "blocked":
    case "waiting_user":
      return "destructive";
    case "building":
    case "reviewing":
    case "planning":
    case "analyzing":
      return "secondary";
    case "intake":
      return "outline";
  }
}

function sessionTitleFromPrompt(prompt: string): string {
  const firstLine = prompt
    .split("\n")
    .map((line) => line.trim())
    .find(Boolean);
  if (!firstLine) return "New build session";
  return firstLine.length > 64 ? `${firstLine.slice(0, 61)}...` : firstLine;
}

function repoNameFromPath(path: string): string {
  const normalized = path.replace(/\/+$/, "");
  const parts = normalized.split("/");
  return parts[parts.length - 1] || path;
}

export function BuildSpacePage() {
  const { sessionId } = useParams<{ sessionId?: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();

  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });

  const buildSpace: SpaceView | undefined = useMemo(
    () => spacesQuery.data?.find((space) => space.id === "build"),
    [spacesQuery.data],
  );
  const spaceReady = Boolean(buildSpace?.installed && buildSpace.enabled);

  const installMutation = useMutation({
    mutationFn: () => spacesApi.install("builtin:build"),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: spaceKeys.all }),
        client.invalidateQueries({ queryKey: spaceKeys.catalog }),
        client.invalidateQueries({ queryKey: buildKeys.all }),
      ]);
    },
  });

  const enableMutation = useMutation({
    mutationFn: () => spacesApi.toggle("build", true),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: spaceKeys.all }),
        client.invalidateQueries({ queryKey: buildKeys.all }),
      ]);
    },
  });

  return (
    <section
      className="flex h-full min-h-0 flex-1 flex-col"
      aria-label="Build Space"
    >
      <AsyncContent
        pending={spacesQuery.isPending}
        error={spacesQuery.error}
        retry={() => spacesQuery.refetch()}
        pendingTitle="Loading Build Space..."
        errorTitle="Unable to load Spaces"
      >
        {!buildSpace || !buildSpace.installed ? (
          <div className="p-6">
            <PageHeading
              title="Build"
              subtitle="Session-driven multi-bot engineering workspace."
            />
            <ErrorNotice error={installMutation.error} />
            <EmptyState
              title="Build Space is not installed"
              description="Install the built-in Build Space to manage coding sessions, isolated git branches, and autonomous team workflows."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  onClick={() => installMutation.mutate()}
                  disabled={installMutation.isPending}
                >
                  <Wrench className="size-4" />
                  Install Build
                </Button>
                <Link
                  to="/spaces"
                  className={buttonVariants({ variant: "outline" })}
                >
                  Open Spaces
                </Link>
              </div>
            </EmptyState>
          </div>
        ) : !spaceReady ? (
          <div className="p-6">
            <PageHeading
              title="Build"
              subtitle="Session-driven multi-bot engineering workspace."
            />
            <ErrorNotice error={enableMutation.error} />
            <EmptyState
              title="Build Space is turned off"
              description="Turn on Build Space to launch engineering sessions and share prompts with your bot team."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  onClick={() => enableMutation.mutate()}
                  disabled={enableMutation.isPending}
                >
                  Enable Build Space
                </Button>
                <Link
                  to="/spaces"
                  className={buttonVariants({ variant: "outline" })}
                >
                  Open Spaces
                </Link>
              </div>
            </EmptyState>
          </div>
        ) : (
          <BuildWorkspace
            sessionId={sessionId}
            onSelectSession={(nextId) => navigate(`/spaces/build/${nextId}`)}
          />
        )}
      </AsyncContent>
    </section>
  );
}

function BuildWorkspace({
  sessionId,
  onSelectSession,
}: {
  sessionId?: string;
  onSelectSession: (id: string) => void;
}) {
  const client = useQueryClient();

  const [showNewSessionForm, setShowNewSessionForm] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [newRepoId, setNewRepoId] = useState("");
  const [newRepoPath, setNewRepoPath] = useState("");
  const [draftMode, setDraftMode] = useState<BuildExecutionMode>("auto_run");

  const [showAddRepoForm, setShowAddRepoForm] = useState(false);
  const [repoPathInput, setRepoPathInput] = useState("");
  const [repoNameInput, setRepoNameInput] = useState("");

  const [composerText, setComposerText] = useState("");

  const reposQuery = useQuery({
    queryKey: buildKeys.repos(),
    queryFn: () => buildApi.listRepos(),
  });

  const sessionsQuery = useQuery({
    queryKey: buildKeys.sessions(),
    queryFn: () => buildApi.listSessions(),
  });

  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });

  const sessions = useMemo(
    () => sessionsQuery.data?.items ?? [],
    [sessionsQuery.data],
  );
  const repos = useMemo(() => reposQuery.data?.items ?? [], [reposQuery.data]);
  const agents = useMemo(
    () => agentsQuery.data?.items ?? [],
    [agentsQuery.data],
  );

  const activeSessionId = sessionId ?? sessions[0]?.id;

  const sessionDetailQuery = useQuery({
    queryKey: buildKeys.session(activeSessionId ?? ""),
    queryFn: () => buildApi.getSession(activeSessionId ?? ""),
    enabled: Boolean(activeSessionId),
  });

  const activeSession: BuildSession | undefined =
    sessionDetailQuery.data?.session ??
    sessions.find((item) => item.id === activeSessionId);

  const activeConversationId = activeSession?.conversationId;

  const conversationQuery = useQuery({
    queryKey: buildKeys.conversation(activeConversationId ?? ""),
    queryFn: () => buildApi.listConversationUpdates(activeConversationId ?? ""),
    enabled: Boolean(activeConversationId),
  });

  useEffect(() => {
    if (!activeConversationId || !activeSession?.id) return;
    const controller = new AbortController();
    watchConversationChanges(
      controller.signal,
      () => {
        void client.invalidateQueries({
          queryKey: buildKeys.conversation(activeConversationId),
        });
        void client.invalidateQueries({
          queryKey: buildKeys.session(activeSession.id),
        });
        void client.invalidateQueries({
          queryKey: buildKeys.sessions(),
        });
      },
      () => undefined,
      activeConversationId,
    );
    return () => controller.abort();
  }, [activeConversationId, activeSession?.id, client]);

  const addRepoMutation = useMutation({
    mutationFn: () =>
      buildApi.createRepo({
        path: repoPathInput.trim(),
        name: repoNameInput.trim() || undefined,
      }),
    onSuccess: async (created) => {
      setRepoPathInput("");
      setRepoNameInput("");
      setShowAddRepoForm(false);
      setNewRepoId(created.id);
      await client.invalidateQueries({ queryKey: buildKeys.repos() });
    },
  });

  const createSessionMutation = useMutation({
    mutationFn: (payload: {
      title: string;
      repoId?: string;
      repoPath?: string;
      mode: BuildExecutionMode;
      initialMessage?: string;
    }) => buildApi.createSession(payload),
    onSuccess: async (created) => {
      setNewTitle("");
      setNewRepoPath("");
      setShowNewSessionForm(false);
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(created.id) }),
      ]);
      onSelectSession(created.id);
    },
  });

  const updateModeMutation = useMutation({
    mutationFn: ({
      id,
      mode,
    }: {
      id: string;
      mode: BuildExecutionMode;
    }) => buildApi.updateSession(id, { mode }),
    onSuccess: async (updated) => {
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(updated.id) }),
      ]);
    },
  });

  const sendMessageMutation = useMutation({
    mutationFn: ({
      id,
      message,
      mode,
      steering,
    }: {
      id: string;
      message: string;
      mode: BuildExecutionMode;
      steering?: { runId: string };
    }) => buildApi.sendMessage(id, { message, mode, steering }),
    onSuccess: async (_, variables) => {
      setComposerText("");
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(variables.id) }),
        ...(activeConversationId
          ? [
              client.invalidateQueries({
                queryKey: buildKeys.conversation(activeConversationId),
              }),
            ]
          : []),
      ]);
    },
  });

  const bootstrapTeamMutation = useMutation({
    mutationFn: () => buildApi.bootstrapTeam(),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
    },
  });

  const agentsById = useMemo(() => {
    const map = new Map<string, Agent>();
    for (const agent of agents) {
      map.set(agent.id, agent);
    }
    return map;
  }, [agents]);

  const rawChatMessages = useMemo(() => {
    const data = conversationQuery.data;
    if (!data) return [];
    return data.kind === "snapshot" ? data.messages : data.upserts;
  }, [conversationQuery.data]);

  const timeline = useMemo<TimelineEntry[]>(() => {
    const chatMessages = rawChatMessages.map(
      (item): TimelineEntry => ({
        kind: "chat",
        id: `chat-${item.message.id}`,
        createdAt: item.message.created_at,
        message: item.message,
      }),
    );
    const peerMessages = (sessionDetailQuery.data?.teamMessages ?? []).map(
      (message): TimelineEntry => ({
        kind: "peer",
        id: `peer-${message.id}`,
        createdAt: message.created_at,
        message,
      }),
    );
    return [...chatMessages, ...peerMessages].sort((a, b) =>
      a.createdAt.localeCompare(b.createdAt),
    );
  }, [rawChatMessages, sessionDetailQuery.data?.teamMessages]);

  const pendingRequests: InputRequest[] = useMemo(
    () => conversationQuery.data?.state?.pendingInputRequests ?? [],
    [conversationQuery.data?.state?.pendingInputRequests],
  );

  const isRunActive = useMemo(() => {
    const activeRunState =
      conversationQuery.data?.state?.activeRun?.state ??
      activeSession?.activeRunState;
    const state = activeRunState?.toLowerCase();
    return Boolean(
      state && !["completed", "failed", "cancelled"].includes(state),
    );
  }, [
    conversationQuery.data?.state?.activeRun?.state,
    activeSession?.activeRunState,
  ]);

  const selectedMode: BuildExecutionMode = activeSession?.mode ?? draftMode;

  const hasStarterRoles = useMemo(() => {
    return (
      agentsById.has("build-architect") &&
      agentsById.has("build-engineer") &&
      agentsById.has("build-reviewer")
    );
  }, [agentsById]);

  const handleSend = () => {
    const text = composerText.trim();
    if (!text) return;

    if (!activeSession) {
      const repoId = newRepoId || repos[0]?.id || undefined;
      createSessionMutation.mutate({
        title: sessionTitleFromPrompt(text),
        repoId,
        repoPath: repoId ? undefined : newRepoPath.trim() || undefined,
        mode: draftMode,
        initialMessage: text,
      });
      setComposerText("");
      return;
    }

    sendMessageMutation.mutate({
      id: activeSession.id,
      message: text,
      mode: activeSession.mode,
      steering:
        isRunActive && activeSession.activeRunId
          ? { runId: activeSession.activeRunId }
          : undefined,
    });
  };

  const handleComposerKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      handleSend();
    }
  };

  const handleCreateSessionSubmit = () => {
    const title = newTitle.trim() || "New build session";
    const repoId = newRepoId || repos[0]?.id || undefined;
    createSessionMutation.mutate({
      title,
      repoId,
      repoPath: repoId ? undefined : newRepoPath.trim() || undefined,
      mode: draftMode,
    });
  };

  const combinedError =
    sessionsQuery.error ||
    reposQuery.error ||
    sessionDetailQuery.error ||
    createSessionMutation.error ||
    sendMessageMutation.error ||
    updateModeMutation.error ||
    addRepoMutation.error ||
    bootstrapTeamMutation.error;

  return (
    <div className="build-shell-grid">
      {/* Left Column: Build Sessions */}
      <aside
        className="flex min-h-0 flex-col border-b border-border bg-card lg:border-r lg:border-b-0"
        aria-label="Build Sessions"
      >
        <div className="flex items-center justify-between gap-2 border-b border-border px-4 py-3">
          <div className="flex items-center gap-2">
            <Layers className="size-4 text-muted-foreground" />
            <h2 className="text-sm font-semibold">Build Sessions</h2>
          </div>
          <Button
            size="sm"
            variant={showNewSessionForm ? "secondary" : "default"}
            onClick={() => setShowNewSessionForm((prev) => !prev)}
          >
            <Plus className="size-3.5" />
            New build
          </Button>
        </div>

        {showNewSessionForm ? (
          <div className="flex flex-col gap-2 border-b border-border bg-muted/40 p-3">
            <Input
              aria-label="Session title"
              placeholder="Feature or bugfix title..."
              value={newTitle}
              onChange={(event) => setNewTitle(event.target.value)}
            />
            {repos.length > 0 ? (
              <select
                aria-label="Select repository"
                className="h-8 rounded-md border border-input bg-background px-2 text-xs outline-none focus-visible:border-ring"
                value={newRepoId || repos[0]?.id || ""}
                onChange={(event) => setNewRepoId(event.target.value)}
              >
                {repos.map((repo) => (
                  <option key={repo.id} value={repo.id}>
                    {repo.name} ({repo.defaultBranch})
                  </option>
                ))}
              </select>
            ) : (
              <Input
                aria-label="Repository path"
                placeholder="Repo path (optional, defaults to workspace)"
                value={newRepoPath}
                onChange={(event) => setNewRepoPath(event.target.value)}
              />
            )}
            <div className="flex items-center gap-1">
              <Button
                type="button"
                size="xs"
                variant={draftMode === "auto_run" ? "default" : "outline"}
                onClick={() => setDraftMode("auto_run")}
              >
                Auto-run
              </Button>
              <Button
                type="button"
                size="xs"
                variant={draftMode === "confirm_plan" ? "default" : "outline"}
                onClick={() => setDraftMode("confirm_plan")}
              >
                Review plan first
              </Button>
            </div>
            <div className="flex items-center justify-end gap-2">
              <Button
                type="button"
                size="xs"
                variant="ghost"
                onClick={() => setShowNewSessionForm(false)}
              >
                Cancel
              </Button>
              <Button
                type="button"
                size="xs"
                onClick={handleCreateSessionSubmit}
                disabled={createSessionMutation.isPending}
              >
                Create session
              </Button>
            </div>
          </div>
        ) : null}

        <ScrollArea className="min-h-0 flex-1">
          <div className="flex flex-col gap-1.5 p-2">
            {sessions.length === 0 ? (
              <p className="px-2 py-4 text-xs text-muted-foreground">
                No build sessions yet. Start one with New build or type a prompt
                in the thread.
              </p>
            ) : (
              sessions.map((session) => {
                const selected = session.id === activeSession?.id;
                return (
                  <button
                    key={session.id}
                    type="button"
                    onClick={() => onSelectSession(session.id)}
                    className={cn(
                      "flex w-full flex-col gap-1.5 rounded-lg border p-2.5 text-left transition-colors",
                      selected
                        ? "border-primary/40 bg-accent"
                        : "border-transparent hover:bg-muted/60",
                    )}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <span className="line-clamp-2 text-xs font-medium text-foreground">
                        {session.title}
                      </span>
                      <Badge variant={statusBadgeVariant(session.status)}>
                        {statusLabel(session.status)}
                      </Badge>
                    </div>
                    <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                      <span className="truncate font-mono">
                        {repoNameFromPath(session.repoPath)}
                      </span>
                      {session.branchName ? (
                        <span className="inline-flex items-center gap-1 font-mono">
                          <GitBranch className="size-3" />
                          {session.branchName}
                        </span>
                      ) : null}
                      <span className="ml-auto">
                        {session.taskCounts.done}/{session.taskCounts.total}{" "}
                        tasks
                      </span>
                    </div>
                  </button>
                );
              })
            )}
          </div>
        </ScrollArea>
      </aside>

      {/* Center Column: Shared Build Thread */}
      <div className="flex min-h-0 flex-col bg-background">
        <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border px-4 py-3">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="truncate text-base font-semibold">
                {activeSession ? activeSession.title : "Build Workspace"}
              </h1>
              {activeSession ? (
                <Badge variant={statusBadgeVariant(activeSession.status)}>
                  {statusLabel(activeSession.status)}
                </Badge>
              ) : null}
              {activeSession?.branchName ? (
                <Badge variant="outline">
                  <GitBranch className="size-3" />
                  <span className="font-mono">{activeSession.branchName}</span>
                </Badge>
              ) : null}
            </div>
            <p className="truncate text-xs text-muted-foreground">
              {activeSession
                ? activeSession.repoPath
                : "Describe a goal below and your bot team will analyze, split tasks, implement, and verify."}
            </p>
          </div>

          <div
            className="flex items-center gap-1 rounded-lg border border-border bg-muted/40 p-1"
            role="group"
            aria-label="Execution mode"
          >
            <Button
              type="button"
              size="xs"
              variant={selectedMode === "auto_run" ? "default" : "ghost"}
              disabled={updateModeMutation.isPending}
              onClick={() => {
                if (activeSession) {
                  updateModeMutation.mutate({
                    id: activeSession.id,
                    mode: "auto_run",
                  });
                } else {
                  setDraftMode("auto_run");
                }
              }}
            >
              Auto-run
            </Button>
            <Button
              type="button"
              size="xs"
              variant={selectedMode === "confirm_plan" ? "default" : "ghost"}
              disabled={updateModeMutation.isPending}
              onClick={() => {
                if (activeSession) {
                  updateModeMutation.mutate({
                    id: activeSession.id,
                    mode: "confirm_plan",
                  });
                } else {
                  setDraftMode("confirm_plan");
                }
              }}
            >
              Review plan first
            </Button>
          </div>
        </header>

        <ErrorNotice error={combinedError} />

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 p-4">
            {!activeSession ? (
              <EmptyState
                title="Start a Build Session"
                description="Write your requirement in the composer below. The team will inspect the repo, create tasks on an isolated git branch, implement, and share proof."
              />
            ) : timeline.length === 0 && pendingRequests.length === 0 ? (
              <EmptyState
                title="Session ready"
                description="Send an engineering goal below to kick off analysis and autonomous team execution."
              />
            ) : (
              timeline.map((entry) => {
                if (entry.kind === "chat") {
                  const isUser = entry.message.role === "user";
                  return (
                    <div
                      key={entry.id}
                      className={cn(
                        "flex items-start gap-3 rounded-lg border p-3",
                        isUser
                          ? "border-primary/20 bg-primary/5"
                          : "border-border bg-card",
                      )}
                    >
                      {isUser ? (
                        <Badge variant="outline">You</Badge>
                      ) : (
                        <MascotAvatar size={28} />
                      )}
                      <div className="min-w-0 flex-1">
                        <div className="mb-1 flex items-center gap-2 text-xs text-muted-foreground">
                          <span className="font-medium text-foreground">
                            {isUser ? "Operator" : "Main Coordinator"}
                          </span>
                          <span>{entry.message.created_at}</span>
                        </div>
                        <MarkdownContent content={entry.message.content} />
                      </div>
                    </div>
                  );
                }

                const sender = agentsById.get(entry.message.from_agent);
                return (
                  <div
                    key={entry.id}
                    className="flex items-start gap-3 rounded-lg border border-border bg-muted/30 p-3"
                  >
                    <AgentAvatar
                      id={entry.message.from_agent}
                      name={sender?.name ?? entry.message.from_agent}
                      avatar={sender?.avatar}
                      size={28}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="mb-1 flex flex-wrap items-center gap-2 text-xs">
                        <span className="font-medium text-foreground">
                          {sender?.name ?? entry.message.from_agent}
                        </span>
                        <span className="text-muted-foreground">
                          to {entry.message.to_agent}
                        </span>
                        <Badge variant="outline">{entry.message.kind}</Badge>
                      </div>
                      <MarkdownContent content={entry.message.content} />
                      {entry.message.boundaries ? (
                        <p className="mt-1.5 font-mono text-xs text-muted-foreground">
                          Scope: {entry.message.boundaries}
                        </p>
                      ) : null}
                      {entry.message.expected_proof ? (
                        <p className="mt-1 text-xs text-muted-foreground">
                          Proof: {entry.message.expected_proof}
                        </p>
                      ) : null}
                    </div>
                  </div>
                );
              })
            )}

            {pendingRequests.map((req) => (
              <QuestionForm
                key={req.requestId}
                request={req}
                conversationKey={buildKeys.conversation(
                  activeConversationId ?? "",
                )}
              />
            ))}

            {isRunActive ? (
              <div className="flex items-center gap-2 rounded-lg border border-border bg-card px-3 py-2 text-xs text-muted-foreground">
                <div className="typing-dots" aria-hidden="true">
                  <span />
                  <span />
                  <span />
                </div>
                <span>Build team is working on {activeSession?.title}...</span>
              </div>
            ) : null}
          </div>
        </ScrollArea>

        <div className="border-t border-border bg-card p-3">
          <div className="mx-auto flex w-full max-w-3xl items-end gap-2">
            <Textarea
              aria-label="Build prompt"
              placeholder={
                isRunActive
                  ? "Steer the active build run..."
                  : "Describe what to build, fix, or refactor..."
              }
              value={composerText}
              onChange={(event) => setComposerText(event.target.value)}
              onKeyDown={handleComposerKeyDown}
              rows={2}
            />
            <Button
              type="button"
              onClick={handleSend}
              disabled={
                !composerText.trim() ||
                sendMessageMutation.isPending ||
                createSessionMutation.isPending
              }
            >
              <Send className="size-4" />
              {isRunActive ? "Steer" : "Send"}
            </Button>
          </div>
        </div>
      </div>

      {/* Right Column: Session Inspector */}
      <aside
        className="flex min-h-0 flex-col border-t border-border bg-card lg:border-t-0 lg:border-l"
        aria-label="Session Inspector"
      >
        <ScrollArea className="min-h-0 flex-1">
          <div className="flex flex-col gap-4 p-4">
            {/* Repository & Branch */}
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between gap-2">
                  <CardTitle>
                    <span className="inline-flex items-center gap-2">
                      <FolderGit2 className="size-4 text-muted-foreground" />
                      Repository & Branch
                    </span>
                  </CardTitle>
                  <Button
                    type="button"
                    size="xs"
                    variant="outline"
                    onClick={() => setShowAddRepoForm((prev) => !prev)}
                  >
                    <Plus className="size-3" />
                    Add repo
                  </Button>
                </div>
              </CardHeader>
              <CardContent>
                <div className="flex flex-col gap-2 text-xs">
                  {showAddRepoForm ? (
                    <div className="flex flex-col gap-2 rounded-md border border-border bg-muted/40 p-2">
                      <Input
                        aria-label="Repository filesystem path"
                        placeholder="/path/to/git/repo"
                        value={repoPathInput}
                        onChange={(event) => setRepoPathInput(event.target.value)}
                      />
                      <Input
                        aria-label="Repository display name"
                        placeholder="Display name (optional)"
                        value={repoNameInput}
                        onChange={(event) => setRepoNameInput(event.target.value)}
                      />
                      <div className="flex justify-end gap-1">
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          onClick={() => setShowAddRepoForm(false)}
                        >
                          Cancel
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          disabled={
                            !repoPathInput.trim() || addRepoMutation.isPending
                          }
                          onClick={() => addRepoMutation.mutate()}
                        >
                          Save repo
                        </Button>
                      </div>
                    </div>
                  ) : null}

                  {activeSession ? (
                    <>
                      <div className="font-mono text-foreground">
                        {activeSession.repoPath}
                      </div>
                      <div className="flex flex-wrap items-center gap-2 text-muted-foreground">
                        <span>Base: {activeSession.baseBranch}</span>
                        {activeSession.branchName ? (
                          <Badge variant="outline">
                            <span className="font-mono">
                              {activeSession.branchName}
                            </span>
                          </Badge>
                        ) : null}
                      </div>
                    </>
                  ) : repos.length > 0 ? (
                    <div className="flex flex-col gap-1">
                      {repos.map((repo) => (
                        <div
                          key={repo.id}
                          className="flex items-center justify-between gap-2 rounded-md border border-border px-2 py-1.5"
                        >
                          <span className="truncate font-medium">
                            {repo.name}
                          </span>
                          <Badge variant="outline">{repo.defaultBranch}</Badge>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <p className="text-muted-foreground">
                      No repositories registered yet. Default workspace will be
                      used until you add one.
                    </p>
                  )}
                </div>
              </CardContent>
            </Card>

            {/* Session Tasks */}
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between gap-2">
                  <CardTitle>Session Tasks</CardTitle>
                  <Link
                    to="/board"
                    className={buttonVariants({
                      size: "xs",
                      variant: "ghost",
                    })}
                  >
                    Open Board
                  </Link>
                </div>
              </CardHeader>
              <CardContent>
                <div className="flex flex-col gap-2 text-xs">
                  {!activeSession ? (
                    <p className="text-muted-foreground">
                      Select or create a session to inspect tasks split by the
                      team.
                    </p>
                  ) : (sessionDetailQuery.data?.tasks ?? []).length === 0 ? (
                    <p className="text-muted-foreground">
                      No tasks created for this session yet.
                    </p>
                  ) : (
                    (sessionDetailQuery.data?.tasks ?? []).map((task) => {
                      const assignee = task.assignedAgent
                        ? agentsById.get(task.assignedAgent)
                        : undefined;
                      return (
                        <div
                          key={task.id}
                          className="flex flex-col gap-1 rounded-md border border-border p-2"
                        >
                          <div className="flex items-start justify-between gap-2">
                            <span className="font-medium text-foreground">
                              {task.title}
                            </span>
                            <Badge variant="outline">{task.status}</Badge>
                          </div>
                          {task.assignedAgent ? (
                            <div className="flex items-center gap-1.5 text-muted-foreground">
                              <AgentAvatar
                                id={task.assignedAgent}
                                name={assignee?.name ?? task.assignedAgent}
                                avatar={assignee?.avatar}
                                size={18}
                              />
                              <span>
                                {assignee?.name ?? task.assignedAgent}
                              </span>
                            </div>
                          ) : null}
                        </div>
                      );
                    })
                  )}
                </div>
              </CardContent>
            </Card>

            {/* Build Team */}
            <Card>
              <CardHeader>
                <div className="flex items-center justify-between gap-2">
                  <CardTitle>
                    <span className="inline-flex items-center gap-2">
                      <Bot className="size-4 text-muted-foreground" />
                      Build Team
                    </span>
                  </CardTitle>
                  {!hasStarterRoles ? (
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      disabled={bootstrapTeamMutation.isPending}
                      onClick={() => bootstrapTeamMutation.mutate()}
                    >
                      <Sparkles className="size-3" />
                      Create starter Build team
                    </Button>
                  ) : null}
                </div>
              </CardHeader>
              <CardContent>
                <div className="flex flex-col gap-2 text-xs">
                  {agents.length === 0 ? (
                    <p className="text-muted-foreground">
                      No bots configured yet. Click Create starter Build team to
                      provision build-architect, build-engineer, and
                      build-reviewer.
                    </p>
                  ) : (
                    agents.map((agent) => (
                      <div
                        key={agent.id}
                        className="flex items-start gap-2 rounded-md border border-border p-2"
                      >
                        <AgentAvatar
                          id={agent.id}
                          name={agent.name}
                          avatar={agent.avatar}
                          size={24}
                        />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5">
                            <span className="font-medium text-foreground">
                              {agent.name}
                            </span>
                            {agent.id.startsWith("build-") ? (
                              <Badge variant="secondary">Build</Badge>
                            ) : null}
                          </div>
                          {agent.owns ? (
                            <p className="line-clamp-2 text-muted-foreground">
                              {agent.owns}
                            </p>
                          ) : null}
                        </div>
                      </div>
                    ))
                  )}
                </div>
              </CardContent>
            </Card>
          </div>
        </ScrollArea>
      </aside>
    </div>
  );
}
