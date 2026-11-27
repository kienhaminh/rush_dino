import {
  useEffect,
  useMemo,
  useState,
  type FormEvent,
  type KeyboardEvent,
} from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import { FolderGit2, GitBranch, Send, Users, Wrench } from "lucide-react";
import { AsyncContent, EmptyState, ErrorNotice } from "@/components/AsyncContent";
import { PageHeading } from "@/components/PageHeading";
import { Badge } from "@/components/ui/badge";
import { Button, buttonVariants } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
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
  type BuildDispatchMode,
  type BuildExecutionMode,
  type BuildProjectAssignmentInput,
  type BuildRepo,
  type BuildSession,
  type BuildSessionStatus,
  type SendBuildSessionMessageResponse,
  type UpdateBuildRepoInput,
} from "./api";
import { ProjectSettingsPanel } from "./ProjectSettingsPanel";
import { ProjectSidebar } from "./ProjectSidebar";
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
              subtitle="Project-first multi-bot engineering workspace."
            />
            <ErrorNotice error={installMutation.error} />
            <EmptyState
              title="Build Space is not installed"
              description="Install the built-in Build Space to manage coding projects, isolated git branches, and autonomous team workflows."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  type="button"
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
              subtitle="Project-first multi-bot engineering workspace."
            />
            <ErrorNotice error={enableMutation.error} />
            <EmptyState
              title="Build Space is turned off"
              description="Turn on Build Space to launch engineering sessions and share prompts with your bot team."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  type="button"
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

  const [selectedProjectId, setSelectedProjectId] = useState<string | "all">(
    "all",
  );
  const [draftMode, setDraftMode] = useState<BuildExecutionMode>("auto_run");
  const [draftDispatchMode, setDraftDispatchMode] =
    useState<BuildDispatchMode>("main_coordinator");
  const [composerText, setComposerText] = useState("");
  const [dispatchNotice, setDispatchNotice] = useState<string | null>(null);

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

  const repos = useMemo(() => reposQuery.data?.items ?? [], [reposQuery.data]);
  const allSessions = useMemo(
    () => sessionsQuery.data?.items ?? [],
    [sessionsQuery.data],
  );
  const agents = useMemo(
    () => agentsQuery.data?.items ?? [],
    [agentsQuery.data],
  );

  const filteredSessions = useMemo(() => {
    if (selectedProjectId === "all") return allSessions;
    return allSessions.filter((s) => s.repoId === selectedProjectId);
  }, [allSessions, selectedProjectId]);

  const activeSessionId = useMemo(() => {
    if (sessionId) return sessionId;
    return filteredSessions[0]?.id ?? allSessions[0]?.id;
  }, [sessionId, filteredSessions, allSessions]);

  const sessionDetailQuery = useQuery({
    queryKey: buildKeys.session(activeSessionId ?? ""),
    queryFn: () => buildApi.getSession(activeSessionId ?? ""),
    enabled: Boolean(activeSessionId),
  });

  const activeSession: BuildSession | undefined =
    sessionDetailQuery.data?.session ??
    allSessions.find((item) => item.id === activeSessionId);

  const activeProject: BuildRepo | undefined = useMemo(() => {
    if (selectedProjectId !== "all") {
      return repos.find((r) => r.id === selectedProjectId);
    }
    if (sessionDetailQuery.data?.project) {
      return sessionDetailQuery.data.project;
    }
    if (activeSession?.repoId) {
      return repos.find((r) => r.id === activeSession.repoId);
    }
    return repos[0];
  }, [selectedProjectId, repos, sessionDetailQuery.data?.project, activeSession?.repoId]);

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
    mutationFn: (input: {
      path: string;
      name?: string;
      description?: string;
      defaultDispatchMode: BuildDispatchMode;
    }) => buildApi.createRepo(input),
    onSuccess: async (created) => {
      setSelectedProjectId(created.id);
      setDraftDispatchMode(created.defaultDispatchMode);
      setDraftMode(created.defaultExecutionMode);
      await client.invalidateQueries({ queryKey: buildKeys.repos() });
    },
  });

  const updateRepoMutation = useMutation({
    mutationFn: ({
      repoId,
      input,
    }: {
      repoId: string;
      input: UpdateBuildRepoInput;
    }) => buildApi.updateRepo(repoId, input),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.repos() }),
        ...(activeSession?.id
          ? [client.invalidateQueries({ queryKey: buildKeys.session(activeSession.id) })]
          : []),
      ]);
    },
  });

  const replaceAssignmentsMutation = useMutation({
    mutationFn: ({
      repoId,
      assignments,
    }: {
      repoId: string;
      assignments: BuildProjectAssignmentInput[];
    }) => buildApi.replaceProjectAssignments(repoId, assignments),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.repos() }),
        ...(activeSession?.id
          ? [client.invalidateQueries({ queryKey: buildKeys.session(activeSession.id) })]
          : []),
      ]);
    },
  });

  const createSessionMutation = useMutation({
    mutationFn: (payload: {
      title: string;
      repoId?: string;
      repoPath?: string;
      mode?: BuildExecutionMode;
      dispatchMode?: BuildDispatchMode;
      initialMessage?: string;
    }) => buildApi.createSession(payload),
    onSuccess: async (created) => {
      if (created.repoId) {
        setSelectedProjectId(created.repoId);
      }
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.repos() }),
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(created.id) }),
      ]);
      onSelectSession(created.id);
    },
  });

  const updateSessionMutation = useMutation({
    mutationFn: ({
      id,
      mode,
      dispatchMode,
    }: {
      id: string;
      mode?: BuildExecutionMode;
      dispatchMode?: BuildDispatchMode;
    }) => buildApi.updateSession(id, { mode, dispatchMode }),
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
      dispatchMode,
      steering,
    }: {
      id: string;
      message: string;
      mode: BuildExecutionMode;
      dispatchMode: BuildDispatchMode;
      steering?: { runId: string };
    }) => buildApi.sendMessage(id, { message, mode, dispatchMode, steering }),
    onSuccess: async (res: SendBuildSessionMessageResponse, variables) => {
      setComposerText("");
      if ((res.dispatched?.length ?? 0) > 0) {
        const names = res.dispatched!
          .map((item) => item.roleLabel || item.agentId)
          .join(", ");
        setDispatchNotice(
          `Dispatched directly to ${res.dispatched!.length} project bot(s): ${names}.`,
        );
      } else if (res.fallbackReason === "no_assigned_bots") {
        setDispatchNotice(
          "No auto-read bots assigned to this project — routed to Main coordinator.",
        );
      } else {
        setDispatchNotice(null);
      }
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
  const selectedDispatchMode: BuildDispatchMode =
    activeSession?.dispatchMode ??
    activeProject?.defaultDispatchMode ??
    draftDispatchMode;

  const autoReadBots = useMemo(
    () => (activeProject?.assignments ?? []).filter((a) => a.autoRead),
    [activeProject],
  );

  const hasStarterRoles = useMemo(() => {
    return (
      agentsById.has("build-architect") &&
      agentsById.has("build-engineer") &&
      agentsById.has("build-reviewer")
    );
  }, [agentsById]);

  const handleSelectProject = (projectId: string | "all") => {
    setSelectedProjectId(projectId);
    if (projectId !== "all") {
      const firstSession = allSessions.find((s) => s.repoId === projectId);
      if (firstSession) {
        onSelectSession(firstSession.id);
      }
      const proj = repos.find((r) => r.id === projectId);
      if (proj) {
        setDraftDispatchMode(proj.defaultDispatchMode);
        setDraftMode(proj.defaultExecutionMode);
      }
    }
  };

  const handleSend = () => {
    const text = composerText.trim();
    if (!text) return;

    if (!activeSession) {
      const repoId =
        selectedProjectId !== "all"
          ? selectedProjectId
          : activeProject?.id || undefined;
      createSessionMutation.mutate({
        title: sessionTitleFromPrompt(text),
        repoId,
        mode: selectedMode,
        dispatchMode: selectedDispatchMode,
        initialMessage: text,
      });
      setComposerText("");
      return;
    }

    sendMessageMutation.mutate({
      id: activeSession.id,
      message: text,
      mode: activeSession.mode,
      dispatchMode: activeSession.dispatchMode,
      steering:
        isRunActive && activeSession.activeRunId
          ? { runId: activeSession.activeRunId }
          : undefined,
    });
  };

  const handleFormSubmit = (event: FormEvent) => {
    event.preventDefault();
    handleSend();
  };

  const handleComposerKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) {
      return;
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      handleSend();
    }
  };

  const combinedError =
    sessionsQuery.error ||
    reposQuery.error ||
    sessionDetailQuery.error ||
    createSessionMutation.error ||
    sendMessageMutation.error ||
    updateSessionMutation.error ||
    addRepoMutation.error ||
    updateRepoMutation.error ||
    replaceAssignmentsMutation.error ||
    bootstrapTeamMutation.error;

  return (
    <div className="build-shell-grid">
      <ProjectSidebar
        repos={repos}
        sessions={filteredSessions}
        selectedProjectId={selectedProjectId}
        activeSessionId={activeSession?.id}
        onSelectProject={handleSelectProject}
        onSelectSession={onSelectSession}
        onCreateProject={(input) => addRepoMutation.mutateAsync(input)}
        creatingProject={addRepoMutation.isPending}
        onCreateSession={(input) => createSessionMutation.mutateAsync(input)}
        creatingSession={createSessionMutation.isPending}
      />

      {/* Center Column: Shared Build Thread */}
      <div className="flex min-h-0 flex-col bg-background">
        <header className="flex flex-wrap items-center justify-between gap-3 border-b border-border px-4 py-3">
          <div className="min-w-[14rem] flex-1">
            <div className="flex flex-wrap items-center gap-2">
              {activeProject ? (
                <Badge variant="outline">
                  <FolderGit2 className="size-3" />
                  <span>{activeProject.name}</span>
                </Badge>
              ) : null}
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
                : "Select a project, assign bots or let Main coordinate, and send your requirement below."}
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {/* Dispatch Mode selector */}
            <div
              className="flex items-center gap-1 rounded-lg border border-border bg-muted/40 p-1"
              role="group"
              aria-label="Dispatch mode"
            >
              <Button
                type="button"
                size="xs"
                aria-pressed={selectedDispatchMode === "main_coordinator"}
                variant={
                  selectedDispatchMode === "main_coordinator"
                    ? "default"
                    : "ghost"
                }
                disabled={updateSessionMutation.isPending}
                onClick={() => {
                  if (activeSession) {
                    updateSessionMutation.mutate({
                      id: activeSession.id,
                      dispatchMode: "main_coordinator",
                    });
                  } else {
                    setDraftDispatchMode("main_coordinator");
                  }
                }}
              >
                Main delegates
              </Button>
              <Button
                type="button"
                size="xs"
                aria-pressed={selectedDispatchMode === "assigned_bots"}
                variant={
                  selectedDispatchMode === "assigned_bots" ? "default" : "ghost"
                }
                disabled={updateSessionMutation.isPending}
                onClick={() => {
                  if (activeSession) {
                    updateSessionMutation.mutate({
                      id: activeSession.id,
                      dispatchMode: "assigned_bots",
                    });
                  } else {
                    setDraftDispatchMode("assigned_bots");
                  }
                }}
              >
                Assigned bots auto-read
              </Button>
            </div>

            {/* Execution Mode selector */}
            <div
              className="flex items-center gap-1 rounded-lg border border-border bg-muted/40 p-1"
              role="group"
              aria-label="Execution mode"
            >
              <Button
                type="button"
                size="xs"
                aria-pressed={selectedMode === "auto_run"}
                variant={selectedMode === "auto_run" ? "default" : "ghost"}
                disabled={updateSessionMutation.isPending}
                onClick={() => {
                  if (activeSession) {
                    updateSessionMutation.mutate({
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
                aria-pressed={selectedMode === "confirm_plan"}
                variant={selectedMode === "confirm_plan" ? "default" : "ghost"}
                disabled={updateSessionMutation.isPending}
                onClick={() => {
                  if (activeSession) {
                    updateSessionMutation.mutate({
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
          </div>
        </header>

        <ErrorNotice error={combinedError} />

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 p-4">
            {!activeSession ? (
              <EmptyState
                title="Start a Build Session"
                description="Write your requirement in the composer below. Assigned project bots will auto-read directly or Main coordinator will split work onto tasks and branches."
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
                        <Badge variant="secondary">{entry.message.state}</Badge>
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
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-2">
            <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
              <div className="flex flex-wrap items-center gap-1.5">
                <Users className="size-3.5" />
                {selectedDispatchMode === "assigned_bots" ? (
                  autoReadBots.length > 0 ? (
                    <span>
                      Direct auto-read ({autoReadBots.length}):{" "}
                      {autoReadBots
                        .map(
                          (b) =>
                            `${b.roleLabel || b.agentId} (@${b.agentId})`,
                        )
                        .join(", ")}
                    </span>
                  ) : (
                    <span>
                      No auto-read bots assigned to{" "}
                      {activeProject?.name ?? "this project"} — prompts fall back
                      to Main coordinator.
                    </span>
                  )
                ) : (
                  <span>
                    Main coordinator reads project instructions and delegates to
                    your team.
                  </span>
                )}
              </div>
              {dispatchNotice ? (
                <span role="status" aria-live="polite" className="text-foreground">
                  {dispatchNotice}
                </span>
              ) : null}
            </div>

            <form onSubmit={handleFormSubmit} className="flex items-end gap-2">
              <label htmlFor="build-prompt-input" className="sr-only">
                Build prompt
              </label>
              <Textarea
                id="build-prompt-input"
                aria-label="Build prompt"
                placeholder={
                  isRunActive
                    ? "Steer the active build run..."
                    : selectedDispatchMode === "assigned_bots" &&
                        autoReadBots.length > 0
                      ? `Describe the work for ${autoReadBots.length} assigned bot(s)...`
                      : "Describe what to build, fix, or refactor..."
                }
                value={composerText}
                onChange={(event) => setComposerText(event.target.value)}
                onKeyDown={handleComposerKeyDown}
                rows={2}
              />
              <Button
                type="submit"
                disabled={
                  !composerText.trim() ||
                  sendMessageMutation.isPending ||
                  createSessionMutation.isPending
                }
              >
                <Send className="size-4" />
                {isRunActive ? "Steer" : "Send"}
              </Button>
            </form>
          </div>
        </div>
      </div>

      {/* Right Column: Project & Session Inspector */}
      <aside
        className="flex min-h-0 flex-col border-t border-border bg-card lg:border-t-0 lg:border-l"
        aria-label="Project and Session Inspector"
      >
        <ScrollArea className="min-h-0 flex-1">
          <div className="flex flex-col gap-4 p-4">
            <ProjectSettingsPanel
              project={activeProject}
              agents={agents}
              hasStarterRoles={hasStarterRoles}
              onSaveProject={(repoId, input) =>
                updateRepoMutation.mutateAsync({ repoId, input })
              }
              savingProject={updateRepoMutation.isPending}
              onSaveAssignments={(repoId, assignments) =>
                replaceAssignmentsMutation.mutateAsync({ repoId, assignments })
              }
              savingAssignments={replaceAssignmentsMutation.isPending}
              onBootstrapTeam={() => bootstrapTeamMutation.mutate()}
              bootstrappingTeam={bootstrapTeamMutation.isPending}
            />

            {/* Repository & Branch */}
            {activeSession ? (
              <Card>
                <CardHeader>
                  <CardTitle>Session Branch</CardTitle>
                </CardHeader>
                <CardContent>
                  <div className="flex flex-col gap-2 text-xs">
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
                  </div>
                </CardContent>
              </Card>
            ) : null}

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
          </div>
        </ScrollArea>
      </aside>
    </div>
  );
}
