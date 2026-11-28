import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/lib/conversationEvents";
import type { TimelineEntry } from "@/components/spaces/BuildMissionFeed";
import {
  researchApi,
  researchKeys,
  type CreateResearchExperimentInput,
  type ResearchExperiment,
} from "./api";
import type { ResearchView } from "./ResearchNav";
import { comparison, isLiveRun, titleFromPrompt } from "./researchMeta";

/** Bots record runs and papers outside the conversation, so the open screen re-reads them. */
const REFRESH_MS = 10_000;

export function useResearchWorkspace({
  experimentId,
  onSelectExperiment,
  onClearExperiment,
}: {
  experimentId?: string;
  onSelectExperiment: (id: string) => void;
  onClearExperiment: () => void;
}) {
  const client = useQueryClient();
  const [navOpen, setNavOpen] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [view, setView] = useState<ResearchView>("feed");
  const [newExperiment, setNewExperiment] = useState<{
    parentId?: string;
  } | null>(null);
  const [chosenProjectId, setChosenProjectId] = useState<string>();
  const [composerText, setComposerText] = useState("");

  const projectsQuery = useQuery({
    queryKey: researchKeys.projects(),
    queryFn: () => researchApi.listProjects(),
    refetchInterval: REFRESH_MS,
  });
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });

  const projects = useMemo(
    () => projectsQuery.data?.items ?? [],
    [projectsQuery.data],
  );
  // The route's experiment, once loaded, names the project; otherwise the first one.
  const routeQuery = useQuery({
    queryKey: researchKeys.experiment(experimentId ?? ""),
    queryFn: () => researchApi.getExperiment(experimentId ?? ""),
    enabled: Boolean(experimentId),
  });
  const projectId =
    chosenProjectId ??
    (experimentId ? routeQuery.data?.experiment.projectId : projects[0]?.id);
  const projectQuery = useQuery({
    queryKey: researchKeys.project(projectId ?? ""),
    queryFn: () => researchApi.getProject(projectId ?? ""),
    refetchInterval: REFRESH_MS,
    enabled: Boolean(projectId),
  });
  const projectDetail = projectQuery.data;
  const project =
    projectDetail?.project ?? projects.find((item) => item.id === projectId);
  const experiments = useMemo(
    () => projectDetail?.experiments ?? [],
    [projectDetail?.experiments],
  );

  // Without one in the route, show the project's most recently updated experiment.
  const activeExperimentId =
    experimentId ??
    [...experiments].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))[0]
      ?.id;
  const experimentQuery = useQuery({
    queryKey: researchKeys.experiment(activeExperimentId ?? ""),
    queryFn: () => researchApi.getExperiment(activeExperimentId ?? ""),
    refetchInterval: REFRESH_MS,
    enabled: Boolean(activeExperimentId),
  });
  const detail = experimentQuery.data;
  const experiment: ResearchExperiment | undefined =
    detail?.experiment ??
    experiments.find((item) => item.id === activeExperimentId);
  const conversationId = experiment?.conversationId;

  const conversationQuery = useQuery({
    queryKey: researchKeys.conversation(conversationId ?? ""),
    queryFn: () => researchApi.listConversationUpdates(conversationId ?? ""),
    enabled: Boolean(conversationId),
  });

  useEffect(() => {
    if (!conversationId) return;
    const controller = new AbortController();
    watchConversationChanges(
      controller.signal,
      () => {
        void client.invalidateQueries({
          queryKey: researchKeys.conversation(conversationId),
        });
        void client.invalidateQueries({ queryKey: researchKeys.all });
      },
      () => undefined,
      conversationId,
    );
    return () => controller.abort();
  }, [conversationId, client]);

  const agentsById = useMemo(() => {
    const map = new Map<string, Agent>();
    for (const agent of agentsQuery.data?.items ?? []) map.set(agent.id, agent);
    return map;
  }, [agentsQuery.data]);

  const addProjectMutation = useMutation({
    mutationFn: (input: { path: string; name?: string }) =>
      researchApi.createProject(input),
    onSuccess: async (created) => {
      setChosenProjectId(created.id);
      onClearExperiment();
      await client.invalidateQueries({ queryKey: researchKeys.projects() });
    },
  });

  const createExperimentMutation = useMutation({
    mutationFn: (input: CreateResearchExperimentInput) =>
      researchApi.createExperiment(input),
    onSuccess: async (created) => {
      setNewExperiment(null);
      setView("feed");
      setChosenProjectId(created.projectId);
      setComposerText("");
      await client.invalidateQueries({ queryKey: researchKeys.all });
      onSelectExperiment(created.id);
    },
  });

  const sendMutation = useMutation({
    mutationFn: ({
      id,
      message,
      runId,
    }: {
      id: string;
      message: string;
      runId?: string;
    }) =>
      researchApi.sendMessage(id, {
        message,
        steering: runId ? { runId, requestId: crypto.randomUUID() } : undefined,
      }),
    onSuccess: async () => {
      setComposerText("");
      await client.invalidateQueries({ queryKey: researchKeys.all });
      if (conversationId) {
        await client.invalidateQueries({
          queryKey: researchKeys.conversation(conversationId),
        });
      }
    },
  });

  const timeline = useMemo<TimelineEntry[]>(() => {
    const data = conversationQuery.data;
    const chat = data
      ? data.kind === "snapshot"
        ? data.messages
        : data.upserts
      : [];
    const entries: TimelineEntry[] = chat.map((item) => ({
      kind: "chat",
      id: `chat-${item.message.id}`,
      createdAt: item.message.created_at,
      message: item.message,
    }));
    for (const message of detail?.teamMessages ?? []) {
      entries.push({
        kind: "peer",
        id: `peer-${message.id}`,
        createdAt: message.created_at,
        message,
      });
    }
    return entries.sort((a, b) => a.createdAt.localeCompare(b.createdAt));
  }, [conversationQuery.data, detail?.teamMessages]);

  const pendingRequests: InputRequest[] =
    conversationQuery.data?.state?.pendingInputRequests ?? [];
  const runState = (
    conversationQuery.data?.state?.activeRun?.state ??
    experiment?.activeRunState
  )?.toLowerCase();
  const working = Boolean(
    runState && !["completed", "failed", "cancelled"].includes(runState),
  );
  const activeRunId =
    conversationQuery.data?.state?.activeRun?.id ?? experiment?.activeRunId;

  const runs = detail?.runs ?? [];
  const liveRun = runs.find(isLiveRun);
  const comparisonRows = project
    ? comparison(experiments, project.primaryMetric)
    : [];

  const sending = sendMutation.isPending || createExperimentMutation.isPending;

  const send = (text: string) => {
    if (!text || sending) return;
    if (!experiment) {
      if (!project) return;
      createExperimentMutation.mutate({
        projectId: project.id,
        title: titleFromPrompt(text),
        initialMessage: text,
      });
      return;
    }
    sendMutation.mutate({
      id: experiment.id,
      message: text,
      runId: working && activeRunId ? activeRunId : undefined,
    });
  };

  const selectExperiment = (id: string) => {
    setView("feed");
    setNewExperiment(null);
    setNavOpen(false);
    onSelectExperiment(id);
  };

  const error =
    projectsQuery.error ||
    projectQuery.error ||
    experimentQuery.error ||
    createExperimentMutation.error ||
    sendMutation.error;

  return {
    navOpen,
    setNavOpen,
    inspectorOpen,
    setInspectorOpen,
    view,
    setView,
    newExperiment,
    setNewExperiment,
    setChosenProjectId,
    composerText,
    setComposerText,
    projects,
    projectDetail,
    project,
    experiments,
    detail,
    experiment,
    conversationId,
    agentsById,
    addProjectMutation,
    createExperimentMutation,
    timeline,
    pendingRequests,
    working,
    runs,
    liveRun,
    comparisonRows,
    sending,
    send,
    selectExperiment,
    error,
  };
}
