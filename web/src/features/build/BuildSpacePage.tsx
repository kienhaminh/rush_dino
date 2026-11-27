import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { GitBranch, Wrench } from "lucide-react";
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
  type BuildExecutionMode,
  type BuildSession,
} from "./api";
import { BuildInspector, type RepoDraft } from "./BuildInspector";
import { BuildMissionFeed, type TimelineEntry } from "./BuildMissionFeed";
import { BuildSessionList, type NewSessionDraft } from "./BuildSessionList";
import {
  sessionTitleFromPrompt,
  statusBadgeVariant,
  statusLabel,
} from "./buildMeta";
import { ModeSwitch } from "./ModeSwitch";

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
              description="Install the built-in Build Space to manage coding sessions, isolated git branches, and autonomous team workflows."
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

const emptyDraft: NewSessionDraft = {
  title: "",
  repoId: "",
  repoPath: "",
  mode: "auto_run",
};

function BuildWorkspace({
  sessionId,
  onSelectSession,
}: {
  sessionId?: string;
  onSelectSession: (id: string) => void;
}) {
  const client = useQueryClient();
  // Below 1024 px the sessions and the inspector open as sheets.
  const compact = useIsMobile(1024);
  const [sessionsOpen, setSessionsOpen] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  const [showNewSessionForm, setShowNewSessionForm] = useState(false);
  const [draft, setDraft] = useState<NewSessionDraft>(emptyDraft);
  const [showAddRepoForm, setShowAddRepoForm] = useState(false);
  const [repoDraft, setRepoDraft] = useState<RepoDraft>({ path: "", name: "" });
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
        path: repoDraft.path.trim(),
        name: repoDraft.name.trim() || undefined,
      }),
    onSuccess: async (created) => {
      setRepoDraft({ path: "", name: "" });
      setShowAddRepoForm(false);
      setDraft((prev) => ({ ...prev, repoId: created.id }));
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
      setDraft((prev) => ({ ...prev, title: "", repoPath: "" }));
      setShowNewSessionForm(false);
      setSessionsOpen(false);
      await Promise.all([
        client.invalidateQueries({ queryKey: buildKeys.sessions() }),
        client.invalidateQueries({ queryKey: buildKeys.session(created.id) }),
      ]);
      onSelectSession(created.id);
    },
  });

  const updateModeMutation = useMutation({
    mutationFn: ({ id, mode }: { id: string; mode: BuildExecutionMode }) =>
      buildApi.updateSession(id, { mode }),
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

  const selectedMode: BuildExecutionMode = activeSession?.mode ?? draft.mode;

  const hasStarterRoles =
    agentsById.has("build-architect") &&
    agentsById.has("build-engineer") &&
    agentsById.has("build-reviewer");

  const sending =
    sendMessageMutation.isPending || createSessionMutation.isPending;

  const handleSend = () => {
    const text = composerText.trim();
    if (!text || sending) return;

    if (!activeSession) {
      const repoId = draft.repoId || repos[0]?.id || undefined;
      createSessionMutation.mutate({
        title: sessionTitleFromPrompt(text),
        repoId,
        repoPath: repoId ? undefined : draft.repoPath.trim() || undefined,
        mode: draft.mode,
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

  const handleCreateSessionSubmit = () => {
    const title = draft.title.trim() || "New build session";
    const repoId = draft.repoId || repos[0]?.id || undefined;
    createSessionMutation.mutate({
      title,
      repoId,
      repoPath: repoId ? undefined : draft.repoPath.trim() || undefined,
      mode: draft.mode,
    });
  };

  const changeMode = (mode: BuildExecutionMode) => {
    if (activeSession) {
      updateModeMutation.mutate({ id: activeSession.id, mode });
    } else {
      setDraft((prev) => ({ ...prev, mode }));
    }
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

  const sessionList = (
    <BuildSessionList
      sessions={sessions}
      repos={repos}
      activeSessionId={activeSession?.id}
      onSelectSession={(id) => {
        setSessionsOpen(false);
        onSelectSession(id);
      }}
      formOpen={showNewSessionForm}
      onToggleForm={setShowNewSessionForm}
      draft={draft}
      onDraftChange={(next) => setDraft((prev) => ({ ...prev, ...next }))}
      onCreate={handleCreateSessionSubmit}
      creating={createSessionMutation.isPending}
      showHeading={!compact}
    />
  );

  const inspector = (
    <BuildInspector
      session={activeSession}
      tasks={sessionDetailQuery.data?.tasks ?? []}
      repos={repos}
      agents={agents}
      agentsById={agentsById}
      addRepoOpen={showAddRepoForm}
      onToggleAddRepo={setShowAddRepoForm}
      repoDraft={repoDraft}
      onRepoDraftChange={(next) =>
        setRepoDraft((prev) => ({ ...prev, ...next }))
      }
      onSaveRepo={() => addRepoMutation.mutate()}
      savingRepo={addRepoMutation.isPending}
      hasStarterRoles={hasStarterRoles}
      onBootstrap={() => bootstrapTeamMutation.mutate()}
      bootstrapping={bootstrapTeamMutation.isPending}
    />
  );

  return (
    <div className="grid h-full min-h-0 grid-cols-1 lg:grid-cols-[17rem_minmax(0,1fr)_19rem]">
      {compact ? (
        <>
          <Sheet open={sessionsOpen} onOpenChange={setSessionsOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <SheetHeading
                title="Build Sessions"
                onClose={() => setSessionsOpen(false)}
              />
              <nav
                aria-label="Build Sessions"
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
                <aside aria-label="Session Inspector">{inspector}</aside>
              </ScrollArea>
            </SheetContent>
          </Sheet>
        </>
      ) : (
        <nav
          aria-label="Build Sessions"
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
            {activeSession ? (
              <p className="flex min-w-0 items-center gap-1 font-mono text-xs text-subtle-foreground">
                {activeSession.branchName ? (
                  <>
                    <GitBranch
                      className="size-3 shrink-0 text-icon"
                      aria-hidden="true"
                    />
                    <span
                      className="max-w-1/2 shrink-0 truncate"
                      title={activeSession.branchName}
                    >
                      {activeSession.branchName}
                    </span>
                    <span aria-hidden="true">·</span>
                  </>
                ) : null}
                <span
                  className="min-w-0 truncate"
                  title={activeSession.repoPath}
                >
                  {activeSession.repoPath}
                </span>
              </p>
            ) : null}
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
          <ModeSwitch
            label="Execution mode"
            mode={selectedMode}
            onChange={changeMode}
            disabled={updateModeMutation.isPending}
          />
        </header>

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 px-4 pt-2 pb-6">
            <ErrorNotice error={combinedError} />
            {!activeSession ? (
              <EmptyState
                title="Start a Build Session"
                description="Write your requirement in the composer below. The team will inspect the repo, create tasks on an isolated git branch, implement, and share proof."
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
          <div className="mx-auto w-full max-w-3xl">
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
            <aside aria-label="Session Inspector">{inspector}</aside>
          </ScrollArea>
        </div>
      )}
    </div>
  );
}
