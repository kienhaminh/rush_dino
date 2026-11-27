import {
  useEffect,
  useMemo,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderGit2, GitBranch, Users, Wrench } from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Composer } from "@/components/ui/composer";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/features/chat/conversationEvents";
import { spaceKeys, spacesApi, type SpaceView } from "@/features/spaces/api";
import { useIsMobile } from "@/hooks/use-mobile";
import {
  buildApi,
  buildKeys,
  type BuildDispatchMode,
  type BuildExecutionMode,
  type BuildProjectAssignmentInput,
  type BuildRepo,
  type BuildSession,
  type SendBuildSessionMessageResponse,
  type UpdateBuildRepoInput,
} from "./api";
import { BuildInspector } from "./BuildInspector";
import { BuildMissionFeed, type TimelineEntry } from "./BuildMissionFeed";
import {
  sessionTitleFromPrompt,
  statusBadgeVariant,
  statusLabel,
} from "./buildMeta";
import { DispatchSwitch, ModeSwitch } from "./ModeSwitch";
import { ProjectSettingsPanel } from "./ProjectSettingsPanel";
import { ProjectSidebar, type NewProjectInput } from "./ProjectSidebar";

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
          <BuildGate error={installMutation.error}>
            <EmptyState
              title="Build Space is not installed"
              description="Install the built-in Build Space to manage coding projects, isolated git branches, and autonomous team workflows."
            >
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button
                  onClick={() => installMutation.mutate()}
                  disabled={installMutation.isPending}
                >
                  <Wrench />
                  Install Build
                </Button>
                <Button
                  variant="secondary"
                  nativeButton={false}
                  render={<Link to="/spaces" />}
                >
                  Open Spaces
                </Button>
              </div>
            </EmptyState>
          </BuildGate>
        ) : !spaceReady ? (
          <BuildGate error={enableMutation.error}>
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
                <Button
                  variant="secondary"
                  nativeButton={false}
                  render={<Link to="/spaces" />}
                >
                  Open Spaces
                </Button>
              </div>
            </EmptyState>
          </BuildGate>
        ) : (
          <BuildWorkspace
            sessionId={sessionId}
            onSelectSession={(nextId) => navigate(`/spaces/build/${nextId}`)}
            onClearSession={() => navigate("/spaces/build")}
          />
        )}
      </AsyncContent>
    </section>
  );
}

function BuildGate({
  error,
  children,
}: {
  error: unknown;
  children: ReactNode;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
      <ErrorNotice error={error} />
      {children}
    </div>
  );
}

/** A sheet's title row with its close button, as ChatInspector draws it. */
function SheetHeading({
  title,
  onClose,
}: {
  title: string;
  onClose: () => void;
}) {
  return (
    <div className="flex items-center justify-between gap-2 px-1">
      <SheetTitle>{title}</SheetTitle>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={`Close ${title.toLowerCase()}`}
        onClick={onClose}
      >
        <QuietIcon name="close" />
      </Button>
    </div>
  );
}

function BuildWorkspace({
  sessionId,
  onSelectSession,
  onClearSession,
}: {
  sessionId?: string;
  onSelectSession: (id: string) => void;
  onClearSession: () => void;
}) {
  const client = useQueryClient();
  // Below 1024 px the sessions and the inspector open as sheets.
  const compact = useIsMobile(1024);
  const [sessionsOpen, setSessionsOpen] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  const [selectedProjectId, setSelectedProjectId] = useState<string | "all">(
    "all",
  );
  // Before a session exists the modes follow the project's defaults until
  // the operator picks one (null = follow the project).
  const [draftMode, setDraftMode] = useState<BuildExecutionMode | null>(null);
  const [draftDispatchMode, setDraftDispatchMode] =
    useState<BuildDispatchMode | null>(null);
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

  const filteredSessions = useMemo(
    () =>
      selectedProjectId === "all"
        ? allSessions
        : allSessions.filter((item) => item.repoId === selectedProjectId),
    [allSessions, selectedProjectId],
  );

  const activeSessionId = sessionId ?? filteredSessions[0]?.id;

  const sessionDetailQuery = useQuery({
    queryKey: buildKeys.session(activeSessionId ?? ""),
    queryFn: () => buildApi.getSession(activeSessionId ?? ""),
    enabled: Boolean(activeSessionId),
  });

  const activeSession: BuildSession | undefined =
    sessionDetailQuery.data?.session ??
    allSessions.find((item) => item.id === activeSessionId);

  const activeProject: BuildRepo | undefined =
    selectedProjectId !== "all"
      ? repos.find((repo) => repo.id === selectedProjectId)
      : (sessionDetailQuery.data?.project ??
        (activeSession?.repoId
          ? repos.find((repo) => repo.id === activeSession.repoId)
          : repos[0]));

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

  const invalidateProject = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: buildKeys.repos() }),
      ...(activeSession?.id
        ? [
            client.invalidateQueries({
              queryKey: buildKeys.session(activeSession.id),
            }),
          ]
        : []),
    ]);
  };

  const addRepoMutation = useMutation({
    mutationFn: (input: NewProjectInput) => buildApi.createRepo(input),
    onSuccess: async (created) => {
      setSelectedProjectId(created.id);
      setDraftMode(null);
      setDraftDispatchMode(null);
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
    onSuccess: invalidateProject,
  });

  const replaceAssignmentsMutation = useMutation({
    mutationFn: ({
      repoId,
      assignments,
    }: {
      repoId: string;
      assignments: BuildProjectAssignmentInput[];
    }) => buildApi.replaceProjectAssignments(repoId, assignments),
    onSuccess: invalidateProject,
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
      if (created.repoId) setSelectedProjectId(created.repoId);
      setSessionsOpen(false);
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
      setDispatchNotice(dispatchNoticeFor(res));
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
    const chatMessages = rawChatMessages.map((item): TimelineEntry => ({
      kind: "chat",
      id: `chat-${item.message.id}`,
      createdAt: item.message.created_at,
      message: item.message,
    }));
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

  const selectedMode: BuildExecutionMode =
    activeSession?.mode ??
    draftMode ??
    activeProject?.defaultExecutionMode ??
    "auto_run";
  const selectedDispatchMode: BuildDispatchMode =
    activeSession?.dispatchMode ??
    draftDispatchMode ??
    activeProject?.defaultDispatchMode ??
    "main_coordinator";

  const autoReadBots = (activeProject?.assignments ?? []).filter(
    (item) => item.autoRead,
  );

  const hasStarterRoles =
    agentsById.has("build-architect") &&
    agentsById.has("build-engineer") &&
    agentsById.has("build-reviewer");

  const sending =
    sendMessageMutation.isPending || createSessionMutation.isPending;

  const handleSelectProject = (projectId: string | "all") => {
    setSelectedProjectId(projectId);
    setDraftMode(null);
    setDraftDispatchMode(null);
    setDispatchNotice(null);
    if (projectId === "all") return;
    // Show the project's first session, or none so a prompt starts one there.
    const first = allSessions.find((item) => item.repoId === projectId);
    if (first) {
      onSelectSession(first.id);
    } else {
      onClearSession();
    }
  };

  const handleSend = () => {
    const text = composerText.trim();
    if (!text || sending) return;

    if (!activeSession) {
      const repoId =
        selectedProjectId !== "all" ? selectedProjectId : activeProject?.id;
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
      dispatchMode: activeSession.dispatchMode ?? selectedDispatchMode,
      steering:
        isRunActive && activeSession.activeRunId
          ? { runId: activeSession.activeRunId }
          : undefined,
    });
  };

  // Enter sends; Shift+Enter breaks the line, and an IME composition
  // (including Safari's keyCode 229 commit) never sends.
  const handleComposerKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      handleSend();
    }
  };

  const changeMode = (mode: BuildExecutionMode) => {
    if (activeSession) {
      updateSessionMutation.mutate({ id: activeSession.id, mode });
    } else {
      setDraftMode(mode);
    }
  };

  const changeDispatchMode = (dispatchMode: BuildDispatchMode) => {
    if (activeSession) {
      updateSessionMutation.mutate({ id: activeSession.id, dispatchMode });
    } else {
      setDraftDispatchMode(dispatchMode);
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

  const sessionList = (
    <ProjectSidebar
      repos={repos}
      sessions={filteredSessions}
      selectedProjectId={selectedProjectId}
      activeSessionId={activeSession?.id}
      onSelectProject={handleSelectProject}
      onSelectSession={(id) => {
        setSessionsOpen(false);
        setDispatchNotice(null);
        onSelectSession(id);
      }}
      onCreateProject={(input) => addRepoMutation.mutateAsync(input)}
      creatingProject={addRepoMutation.isPending}
      onCreateSession={(input) => createSessionMutation.mutateAsync(input)}
      creatingSession={createSessionMutation.isPending}
      showHeading={!compact}
    />
  );

  const inspector = (
    <BuildInspector
      session={activeSession}
      tasks={sessionDetailQuery.data?.tasks ?? []}
      agentsById={agentsById}
    >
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
    </BuildInspector>
  );

  const dispatchHint =
    selectedDispatchMode === "assigned_bots"
      ? autoReadBots.length > 0
        ? `Direct auto-read (${autoReadBots.length}): ${autoReadBots
            .map((bot) => `${bot.roleLabel || bot.agentId} (@${bot.agentId})`)
            .join(", ")}`
        : `No auto-read bots assigned to ${activeProject?.name ?? "this project"} — prompts fall back to Main coordinator.`
      : "Main coordinator reads project instructions and delegates to your team.";

  return (
    <div className="grid h-full min-h-0 grid-cols-1 lg:grid-cols-[17rem_minmax(0,1fr)_20rem]">
      {compact ? (
        <>
          <Sheet open={sessionsOpen} onOpenChange={setSessionsOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <SheetHeading
                title="Build Sessions"
                onClose={() => setSessionsOpen(false)}
              />
              <nav
                aria-label="Projects and Build Sessions"
                className="flex min-h-0 flex-1 flex-col"
              >
                {sessionList}
              </nav>
            </SheetContent>
          </Sheet>
          <Sheet open={inspectorOpen} onOpenChange={setInspectorOpen}>
            <SheetContent side="right" showCloseButton={false} size="sm">
              <SheetHeading
                title="Session Inspector"
                onClose={() => setInspectorOpen(false)}
              />
              <ScrollArea className="min-h-0 flex-1">
                <aside aria-label="Project and Session Inspector">
                  {inspector}
                </aside>
              </ScrollArea>
            </SheetContent>
          </Sheet>
        </>
      ) : (
        <nav
          aria-label="Projects and Build Sessions"
          className="flex min-h-0 flex-col border-r border-hair"
        >
          {sessionList}
        </nav>
      )}

      <section aria-label="Build thread" className="flex min-h-0 flex-col">
        <header className="flex min-h-13 shrink-0 flex-wrap items-center gap-x-3 gap-y-2 px-4 py-2">
          {compact ? (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label="Show build sessions"
              onClick={() => setSessionsOpen(true)}
            >
              <QuietIcon name="list" />
            </Button>
          ) : null}
          <div className="flex min-w-0 flex-1 basis-40 flex-col">
            <div className="flex min-w-0 items-center gap-2">
              <h1 className="min-w-0 truncate text-base font-medium">
                {activeSession ? activeSession.title : "Build Workspace"}
              </h1>
              {activeSession ? (
                <Badge variant={statusBadgeVariant(activeSession.status)}>
                  {statusLabel(activeSession.status)}
                </Badge>
              ) : null}
            </div>
            <p className="flex min-w-0 items-center gap-1 font-mono text-xs text-subtle-foreground">
              {activeProject ? (
                <>
                  <FolderGit2
                    className="size-3 shrink-0 text-icon"
                    aria-hidden="true"
                  />
                  <span className="max-w-1/3 shrink-0 truncate font-sans">
                    {activeProject.name}
                  </span>
                  {activeSession ? <span aria-hidden="true">·</span> : null}
                </>
              ) : null}
              {activeSession?.branchName ? (
                <>
                  <GitBranch
                    className="size-3 shrink-0 text-icon"
                    aria-hidden="true"
                  />
                  <span
                    className="max-w-1/3 shrink-0 truncate"
                    title={activeSession.branchName}
                  >
                    {activeSession.branchName}
                  </span>
                  <span aria-hidden="true">·</span>
                </>
              ) : null}
              {activeSession ? (
                <span
                  className="min-w-0 truncate"
                  title={activeSession.repoPath}
                >
                  {activeSession.repoPath}
                </span>
              ) : null}
            </p>
          </div>
          {compact ? (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label="Show session inspector"
              onClick={() => setInspectorOpen(true)}
            >
              <QuietIcon name="panelR" />
            </Button>
          ) : null}
          <div className="flex flex-wrap items-center gap-2">
            <DispatchSwitch
              label="Dispatch mode"
              mode={selectedDispatchMode}
              onChange={changeDispatchMode}
              disabled={updateSessionMutation.isPending}
            />
            <ModeSwitch
              label="Execution mode"
              mode={selectedMode}
              onChange={changeMode}
              disabled={updateSessionMutation.isPending}
            />
          </div>
        </header>

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 px-4 pt-2 pb-6">
            <ErrorNotice error={combinedError} />
            {!activeSession ? (
              <EmptyState
                title="Start a Build Session"
                description="Write your requirement in the composer below. The project's assigned bots read it directly, or Main splits it into tasks on an isolated git branch."
              />
            ) : timeline.length === 0 &&
              pendingRequests.length === 0 &&
              !isRunActive ? (
              <EmptyState
                title="Session ready"
                description="Send an engineering goal below to kick off analysis and autonomous team execution."
              />
            ) : (
              <BuildMissionFeed
                timeline={timeline}
                agentsById={agentsById}
                pendingRequests={pendingRequests}
                conversationKey={buildKeys.conversation(
                  activeConversationId ?? "",
                )}
                working={isRunActive}
                sessionTitle={activeSession.title}
              />
            )}
          </div>
        </ScrollArea>

        <div className="shrink-0 px-4 pt-1 pb-4">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-1.5">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-xs text-subtle-foreground">
              <span className="flex min-w-0 items-center gap-1.5">
                <Users
                  className="size-3.5 shrink-0 text-icon"
                  aria-hidden="true"
                />
                <span className="min-w-0">{dispatchHint}</span>
              </span>
              {dispatchNotice ? (
                <span
                  role="status"
                  aria-live="polite"
                  className="text-foreground"
                >
                  {dispatchNotice}
                </span>
              ) : null}
            </div>
            <Composer
              label="Build prompt"
              placeholder={
                isRunActive
                  ? "Steer the active build run…"
                  : selectedDispatchMode === "assigned_bots" &&
                      autoReadBots.length > 0
                    ? `Describe the work for ${autoReadBots.length} assigned bot(s)…`
                    : "Describe what to build, fix, or refactor…"
              }
              value={composerText}
              onValueChange={setComposerText}
              onSubmit={handleSend}
              submitOnEnter={false}
              textareaProps={{ onKeyDown: handleComposerKeyDown }}
              sendLabel={isRunActive ? "Steer" : "Send"}
              sending={sending}
              rows={2}
              tools={
                isRunActive ? (
                  <span className="px-1 text-xs text-subtle-foreground">
                    Steers the team at the next safe step
                  </span>
                ) : null
              }
            />
          </div>
        </div>
      </section>

      {compact ? null : (
        <div className="flex min-h-0 flex-col border-l border-hair">
          <ScrollArea className="min-h-0 flex-1">
            <aside aria-label="Project and Session Inspector">
              {inspector}
            </aside>
          </ScrollArea>
        </div>
      )}
    </div>
  );
}

/** The line under the composer after a send: who got the prompt. */
function dispatchNoticeFor(
  res: SendBuildSessionMessageResponse,
): string | null {
  const dispatched = res.dispatched ?? [];
  if (dispatched.length > 0) {
    const names = dispatched
      .map((item) => item.roleLabel || item.agentId)
      .join(", ");
    return `Dispatched directly to ${dispatched.length} project bot(s): ${names}.`;
  }
  if (res.fallbackReason === "no_assigned_bots") {
    return "No auto-read bots assigned to this project — routed to Main coordinator.";
  }
  return null;
}
