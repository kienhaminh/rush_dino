import { useEffect, useMemo, useState, type KeyboardEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/lib/conversationEvents";
import { ApiError } from "@/lib/http";
import type { TimelineEntry } from "@/components/spaces/BuildMissionFeed";
import {
  buildApi,
  buildKeys,
  type BuildRepo,
  type BuildSession,
  type CreateBuildRepoInput,
  type CreateBuildSessionInput,
  type UpdateBuildRepoInput,
} from "./api";
import { sessionTitleFromPrompt } from "./buildMeta";
import type { PinTarget } from "./project/ProjectSidebar";
import { usePanelShortcuts } from "./session/usePanelShortcuts";
import { useSessionPanelState } from "./session/useSessionPanelState";
import { useSidePanelLayout } from "./session/useSidePanelLayout";

export function useBuildWorkspace({
  sessionId,
  compact,
  onSelectSession,
  onClearSession,
}: {
  sessionId?: string;
  compact: boolean;
  onSelectSession: (id: string) => void;
  onClearSession: () => void;
}) {
  const client = useQueryClient();
  const [sessionsOpen, setSessionsOpen] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const sidePanel = useSidePanelLayout();

  // An empty thread waiting for its first prompt, and the project it opens in.
  const [blankThread, setBlankThread] = useState<{ projectId?: string } | null>(
    null,
  );
  const [composerText, setComposerText] = useState("");
  const [projectFormOpen, setProjectFormOpen] = useState(false);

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
  const [panelState, updatePanel] = useSessionPanelState(activeSessionId);
  const showPanel = () => {
    if (compact) setInspectorOpen(true);
    else sidePanel.setOpen(true);
  };
  usePanelShortcuts({
    enabled: true,
    state: panelState,
    update: updatePanel,
    open: compact ? inspectorOpen : sidePanel.open,
    setOpen: compact ? setInspectorOpen : sidePanel.setOpen,
  });

  const sessionDetailQuery = useQuery({
    queryKey: buildKeys.session(activeSessionId ?? ""),
    queryFn: () => buildApi.getSession(activeSessionId ?? ""),
    enabled: Boolean(activeSessionId),
  });

  const activeSession: BuildSession | undefined =
    sessionDetailQuery.data?.session ??
    allSessions.find((item) => item.id === activeSessionId);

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
      setProjectFormOpen(false);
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
    (agentsById.has("build-lead") || agentsById.has("build-architect")) &&
    agentsById.has("build-engineer") &&
    agentsById.has("build-reviewer");

  const sending =
    sendMessageMutation.isPending || createSessionMutation.isPending;

  const handleNewThread = (projectId?: string) => {
    setSessionsOpen(false);
    setBlankThread({ projectId: projectId ?? activeProject?.id });
    onClearSession();
  };

  // The new session screen picks a project without opening any of its sessions.
  const handlePickProject = (projectId: string) => {
    setBlankThread({ projectId });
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

  return {
    sessionsOpen,
    setSessionsOpen,
    inspectorOpen,
    setInspectorOpen,
    sidePanel,
    composerText,
    setComposerText,
    repos,
    allSessions,
    activeSession,
    activeProject,
    activeConversationId,
    panelState,
    updatePanel,
    showPanel,
    sessionDetailQuery,
    agentsById,
    timeline,
    pendingRequests,
    isRunActive,
    hasStarterRoles,
    sending,
    addRepoMutation,
    updateRepoMutation,
    createSessionMutation,
    pinMutation,
    bootstrapTeamMutation,
    reviewPending,
    reviewProject,
    reviewMutation,
    combinedError,
    handleNewThread,
    handlePickProject,
    projectFormOpen,
    setProjectFormOpen,
    handleSend,
    handleComposerKeyDown,
  };
}
