import {
  useEffect,
  useMemo,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { cn } from "cn";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderGit2, GitBranch, Wrench } from "lucide-react";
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
import {
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
} from "@/components/ui/message-scroller";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/features/chat/conversationEvents";
import { MarkdownLinkProvider } from "@/features/chat/MarkdownContent";
import { OfficePagePanel } from "@/features/office/OfficePagePanel";
import { useOfficePagePanel } from "@/features/office/useOfficePagePanel";
import { spaceKeys, spacesApi, type SpaceView } from "@/features/spaces/api";
import { useIsMobile } from "@/hooks/use-mobile";
import { ApiError } from "@/lib/http";
import {
  buildApi,
  buildKeys,
  type CreateBuildRepoInput,
  type CreateBuildSessionInput,
  type BuildRepo,
  type BuildSession,
  type UpdateBuildRepoInput,
} from "./api";
import { BuildInspector } from "./BuildInspector";
import { BuildSidePanel, type SidePanelViewer } from "./BuildSidePanel";
import { useSidePanelLayout } from "./useSidePanelLayout";
import { BuildMissionFeed, type TimelineEntry } from "./BuildMissionFeed";
import {
  sessionTitleFromPrompt,
  statusBadgeVariant,
  statusLabel,
} from "./buildMeta";
import { ProjectReviewNotice } from "./ProjectReviewNotice";
import { ProjectSettingsPanel } from "./ProjectSettingsPanel";
import { ProjectSidebar, type PinTarget } from "./ProjectSidebar";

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
  const sidePanel = useSidePanelLayout();
  const [viewer, setViewer] = useState<{
    sessionId?: string;
    view: SidePanelViewer;
  } | null>(null);

  // An empty thread waiting for its first prompt, and the project it opens in.
  const [blankThread, setBlankThread] = useState<{ projectId?: string } | null>(
    null,
  );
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

  const repos = useMemo(() => reposQuery.data?.items ?? [], [reposQuery.data]);
  const allSessions = useMemo(
    () => sessionsQuery.data?.items ?? [],
    [sessionsQuery.data],
  );
  const agents = useMemo(
    () => agentsQuery.data?.items ?? [],
    [agentsQuery.data],
  );

  const activeSessionId =
    sessionId ?? (blankThread ? undefined : allSessions[0]?.id);
  // An Office page linked in the feed opens in the inspector's place, for
  // the session it was opened in.
  const officePage = useOfficePagePanel(activeSessionId);

  const sessionDetailQuery = useQuery({
    queryKey: buildKeys.session(activeSessionId ?? ""),
    queryFn: () => buildApi.getSession(activeSessionId ?? ""),
    enabled: Boolean(activeSessionId),
  });

  const activeSession: BuildSession | undefined =
    sessionDetailQuery.data?.session ??
    allSessions.find((item) => item.id === activeSessionId);

  // A session's own project; otherwise the empty thread's, or the first one.
  const activeProject: BuildRepo | undefined = activeSession
    ? (sessionDetailQuery.data?.project ??
      repos.find((repo) => repo.id === activeSession.repoId))
    : (repos.find((repo) => repo.id === blankThread?.projectId) ?? repos[0]);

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
    mutationFn: (input: CreateBuildRepoInput) => buildApi.createRepo(input),
    onSuccess: async (created) => {
      setBlankThread({ projectId: created.id });
      onClearSession();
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

  const createSessionMutation = useMutation({
    mutationFn: (payload: CreateBuildSessionInput) =>
      buildApi.createSession(payload),
    onSuccess: async (created) => {
      setSessionsOpen(false);
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.repos() }),
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(created.id) }),
      ]);
      onSelectSession(created.id);
    },
  });

  const sendMessageMutation = useMutation({
    mutationFn: ({
      id,
      message,
      steering,
    }: {
      id: string;
      message: string;
      steering?: { runId: string };
    }) => buildApi.sendMessage(id, { message, steering }),
    onSuccess: async (_response, variables) => {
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

  const pinMutation = useMutation({
    mutationFn: async ({
      target,
      pinned,
    }: {
      target: PinTarget;
      pinned: boolean;
    }): Promise<unknown> =>
      target.kind === "project"
        ? buildApi.pinRepo(target.id, pinned)
        : buildApi.pinSession(target.id, pinned),
    onSuccess: async (_result, { target }) => {
      await client.invalidateQueries({
        queryKey:
          target.kind === "project" ? buildKeys.repos() : buildKeys.sessions(),
      });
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

  const hasStarterRoles =
    agentsById.has("build-architect") &&
    agentsById.has("build-engineer") &&
    agentsById.has("build-reviewer");

  const sending =
    sendMessageMutation.isPending || createSessionMutation.isPending;

  const handleSelectProject = (projectId: string) => {
    setSessionsOpen(false);
    // Show the project's first session, or an empty thread there.
    const first = allSessions.find((item) => item.repoId === projectId);
    if (first) {
      onSelectSession(first.id);
    } else {
      setBlankThread({ projectId });
      onClearSession();
    }
  };

  const handleNewThread = () => {
    setSessionsOpen(false);
    setBlankThread({ projectId: activeProject?.id });
    onClearSession();
  };

  const handleSend = () => {
    const text = composerText.trim();
    if (!text || sending) return;

    if (!activeSession) {
      if (!activeProject) return;
      createSessionMutation.mutate({
        title: sessionTitleFromPrompt(text),
        repoId: activeProject.id,
        initialMessage: text,
      });
      setComposerText("");
      return;
    }

    sendMessageMutation.mutate({
      id: activeSession.id,
      message: text,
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

  // A project a removed in-place session could write waits for the operator's review.
  const reviewPending =
    createSessionMutation.error instanceof ApiError &&
    createSessionMutation.error.code === "project_needs_review"
      ? createSessionMutation.variables
      : undefined;
  const reviewProject = reviewPending
    ? repos.find((repo) => repo.id === reviewPending.repoId)
    : undefined;
  const reviewMutation = useMutation({
    mutationFn: async (payload: CreateBuildSessionInput) => {
      if (payload.repoId) await buildApi.reviewRepo(payload.repoId);
      return payload;
    },
    onSuccess: (payload) => createSessionMutation.mutate(payload),
  });

  const combinedError =
    sessionsQuery.error ||
    reposQuery.error ||
    sessionDetailQuery.error ||
    (reviewPending ? null : createSessionMutation.error) ||
    reviewMutation.error ||
    sendMessageMutation.error ||
    addRepoMutation.error ||
    pinMutation.error ||
    updateRepoMutation.error ||
    bootstrapTeamMutation.error;

  const sessionList = (
    <ProjectSidebar
      repos={repos}
      sessions={allSessions}
      openProjectId={activeProject?.id}
      activeSessionId={activeSession?.id}
      onSelectProject={handleSelectProject}
      onSelectSession={(id) => {
        setSessionsOpen(false);
        onSelectSession(id);
      }}
      onNewThread={handleNewThread}
      onPin={(target, pinned) => pinMutation.mutate({ target, pinned })}
      onCreateProject={(input) => addRepoMutation.mutateAsync(input)}
      creatingProject={addRepoMutation.isPending}
    />
  );

  const openViewer = (view: SidePanelViewer | null) => {
    setViewer(view ? { sessionId: activeSession?.id, view } : null);
    if (view) {
      if (compact) setInspectorOpen(true);
      else sidePanel.setOpen(true);
    }
  };
  const activeViewer =
    viewer && viewer.sessionId === activeSession?.id ? viewer.view : null;

  const inspector = (
    <BuildInspector
      onOpenDiff={(path) => openViewer({ kind: "diff", path })}
      session={activeSession}
      tasks={sessionDetailQuery.data?.tasks ?? []}
      teamMessages={sessionDetailQuery.data?.teamMessages ?? []}
      agentsById={agentsById}
    >
      <ProjectSettingsPanel
        project={activeProject}
        hasStarterRoles={hasStarterRoles}
        onSaveProject={(repoId, input) =>
          updateRepoMutation.mutateAsync({ repoId, input })
        }
        savingProject={updateRepoMutation.isPending}
        onBootstrapTeam={() => bootstrapTeamMutation.mutate()}
        bootstrappingTeam={bootstrapTeamMutation.isPending}
      />
    </BuildInspector>
  );

  const panel = (desktop: boolean) => (
    <BuildSidePanel
      sessionId={activeSession?.id}
      overview={inspector}
      viewer={activeViewer}
      onViewer={openViewer}
      onClose={desktop ? () => sidePanel.setOpen(false) : undefined}
      onResizeStart={desktop ? sidePanel.onResizeStart : undefined}
    />
  );

  return (
    <div
      className={cn(
        "grid h-full min-h-0 grid-cols-1",
        sidePanel.open
          ? "lg:grid-cols-[17rem_minmax(0,1fr)_min(var(--side-panel-width),max(280px,calc(100%-41rem)))]"
          : "lg:grid-cols-[17rem_minmax(0,1fr)]",
      )}
      style={{ "--side-panel-width": `${sidePanel.width}px` } as CSSProperties}
    >
      {compact ? (
        <>
          <Sheet open={sessionsOpen} onOpenChange={setSessionsOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <SheetHeading
                title="Threads"
                onClose={() => setSessionsOpen(false)}
              />
              <nav
                aria-label="Threads"
                className="flex min-h-0 flex-1 flex-col"
              >
                {sessionList}
              </nav>
            </SheetContent>
          </Sheet>
          <Sheet
            open={inspectorOpen}
            onOpenChange={(open) => {
              setInspectorOpen(open);
              if (!open) officePage.close();
            }}
          >
            <SheetContent side="right" showCloseButton={false} size="sm">
              {officePage.pageId ? (
                <>
                  <SheetTitle className="sr-only">Office page</SheetTitle>
                  <OfficePagePanel
                    pageId={officePage.pageId}
                    onClose={officePage.close}
                  />
                </>
              ) : (
                <>
                  <SheetHeading
                    title="Side panel"
                    onClose={() => setInspectorOpen(false)}
                  />
                  <aside
                    aria-label="Side panel"
                    className="flex min-h-0 flex-1 flex-col"
                  >
                    {panel(false)}
                  </aside>
                </>
              )}
            </SheetContent>
          </Sheet>
        </>
      ) : (
        <nav
          aria-label="Threads"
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
              aria-label="Show threads"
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
          {compact || !sidePanel.open ? (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label="Show side panel"
              onClick={() =>
                compact ? setInspectorOpen(true) : sidePanel.setOpen(true)
              }
            >
              <QuietIcon name="panelR" />
            </Button>
          ) : null}
        </header>

        <MessageScrollerProvider
          key={activeSession?.id ?? "empty"}
          autoScroll
          defaultScrollPosition="end"
        >
          <MessageScroller className="min-h-0 flex-1">
            <MessageScrollerViewport aria-label="Build conversation">
              <MessageScrollerContent
                className="mx-auto mt-2 w-full max-w-3xl"
                layout="transcript"
              >
                {combinedError ? (
                  <MessageScrollerItem messageId="error-notice">
                    <ErrorNotice error={combinedError} />
                  </MessageScrollerItem>
                ) : null}
                {reviewPending ? (
                  <MessageScrollerItem messageId="project-review">
                    <ProjectReviewNotice
                      projectName={reviewProject?.name ?? "this project"}
                      confirming={
                        reviewMutation.isPending ||
                        createSessionMutation.isPending
                      }
                      onConfirm={() => reviewMutation.mutate(reviewPending)}
                    />
                  </MessageScrollerItem>
                ) : null}
                {!activeSession ? (
                  <MessageScrollerItem messageId="empty-no-session">
                    <EmptyState
                      title="Start a Build Session"
                      description={
                        activeProject
                          ? "Describe the work you want to start in this project."
                          : "Add a project folder to start a session."
                      }
                    />
                  </MessageScrollerItem>
                ) : timeline.length === 0 &&
                  pendingRequests.length === 0 &&
                  !isRunActive ? (
                  <MessageScrollerItem messageId="empty-ready">
                    <EmptyState
                      title="Session ready"
                      description="Send an engineering goal below to kick off analysis and autonomous team execution."
                    />
                  </MessageScrollerItem>
                ) : (
                  <MarkdownLinkProvider
                    value={(href) => {
                      const opened = officePage.openLink(href);
                      if (opened) {
                        if (compact) setInspectorOpen(true);
                        else sidePanel.setOpen(true);
                      }
                      return opened;
                    }}
                  >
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
                  </MarkdownLinkProvider>
                )}
              </MessageScrollerContent>
            </MessageScrollerViewport>
            <MessageScrollerButton aria-label="Scroll to latest" />
          </MessageScroller>
        </MessageScrollerProvider>

        <div className="shrink-0 px-4 pt-1 pb-4">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-1.5">
            <Composer
              label="Build prompt"
              placeholder={
                isRunActive
                  ? "Steer the active build run…"
                  : "Describe what to build, fix, or refactor…"
              }
              value={composerText}
              onValueChange={setComposerText}
              onSubmit={handleSend}
              submitOnEnter={false}
              textareaProps={{ onKeyDown: handleComposerKeyDown }}
              sendLabel={isRunActive ? "Steer" : "Send"}
              sending={sending}
              canSubmit={
                Boolean(activeSession || activeProject) &&
                Boolean(composerText.trim())
              }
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

      {compact || !sidePanel.open ? null : officePage.pageId ? (
        <div className="flex min-h-0 flex-col border-l border-hair">
          <OfficePagePanel
            pageId={officePage.pageId}
            onClose={officePage.close}
          />
        </div>
      ) : (
        <aside
          aria-label="Side panel"
          className="flex min-h-0 flex-col border-l border-hair"
        >
          {panel(true)}
        </aside>
      )}
    </div>
  );
}
