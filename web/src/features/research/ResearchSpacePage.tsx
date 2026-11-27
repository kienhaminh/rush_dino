import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Users } from "lucide-react";
import { Link, useNavigate, useParams } from "react-router-dom";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Composer } from "@/components/ui/composer";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import type { InputRequest } from "@/features/chat/api";
import { watchConversationChanges } from "@/features/chat/conversationEvents";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { useIsMobile } from "@/hooks/use-mobile";
import {
  BuildMissionFeed,
  type TimelineEntry,
} from "../build/BuildMissionFeed";
import {
  researchApi,
  researchKeys,
  type CreateResearchExperimentInput,
  type ResearchExperiment,
} from "./api";
import { ComparisonCard } from "./ResearchCharts";
import { ResearchInspector } from "./ResearchInspector";
import { ResearchNav, type ResearchView } from "./ResearchNav";
import {
  CompareView,
  ComputeView,
  LiteratureView,
  NewExperimentForm,
} from "./ResearchProjectViews";
import { comparison, isLiveRun, titleFromPrompt } from "./researchMeta";

const SPACE_ID = "research";
/** Bots record runs and papers outside the conversation, so the open screen re-reads them. */
const REFRESH_MS = 10_000;

export function ResearchSpacePage() {
  const { experimentId } = useParams<{ experimentId?: string }>();
  const navigate = useNavigate();
  const client = useQueryClient();
  const spacesQuery = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });
  const space = spacesQuery.data?.find((item) => item.id === SPACE_ID);
  const refresh = () =>
    Promise.all([
      client.invalidateQueries({ queryKey: spaceKeys.all }),
      client.invalidateQueries({ queryKey: spaceKeys.catalog }),
      client.invalidateQueries({ queryKey: researchKeys.all }),
    ]);
  const installMutation = useMutation({
    mutationFn: () => spacesApi.install("builtin:research"),
    onSuccess: refresh,
  });
  const enableMutation = useMutation({
    mutationFn: () => spacesApi.toggle(SPACE_ID, true),
    onSuccess: refresh,
  });

  return (
    <section
      className="flex h-full min-h-0 flex-1 flex-col"
      aria-label="Research Space"
    >
      <AsyncContent
        pending={spacesQuery.isPending}
        error={spacesQuery.error}
        retry={() => spacesQuery.refetch()}
        pendingTitle="Loading Research Space..."
        errorTitle="Unable to load Spaces"
      >
        {!space?.installed ? (
          <Gate
            error={installMutation.error}
            title="Research Space is not installed"
            description="Install the built-in Research Space to run experiments on their own branches and track runs, metrics and papers with your team."
            action="Install Research"
            pending={installMutation.isPending}
            onAction={() => installMutation.mutate()}
          />
        ) : !space.enabled ? (
          <Gate
            error={enableMutation.error}
            title="Research Space is turned off"
            description="Turn on Research Space to work on experiments with your team."
            action="Enable Research Space"
            pending={enableMutation.isPending}
            onAction={() => enableMutation.mutate()}
          />
        ) : (
          <ResearchWorkspace
            experimentId={experimentId}
            onSelectExperiment={(id) => navigate(`/spaces/research/${id}`)}
            onClearExperiment={() => navigate("/spaces/research")}
          />
        )}
      </AsyncContent>
    </section>
  );
}

function Gate({
  error,
  title,
  description,
  action,
  pending,
  onAction,
}: {
  error: unknown;
  title: string;
  description: string;
  action: string;
  pending: boolean;
  onAction: () => void;
}) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 p-6">
      <ErrorNotice error={error} />
      <EmptyState title={title} description={description}>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <Button onClick={onAction} disabled={pending}>
            {action}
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
    </div>
  );
}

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

function ResearchWorkspace({
  experimentId,
  onSelectExperiment,
  onClearExperiment,
}: {
  experimentId?: string;
  onSelectExperiment: (id: string) => void;
  onClearExperiment: () => void;
}) {
  const client = useQueryClient();
  const compact = useIsMobile(1024);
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

  const nav = (
    <ResearchNav
      projects={projects}
      project={project}
      experiments={experiments}
      activeExperimentId={experiment?.id}
      view={newExperiment ? "compare" : view}
      onSelectProject={(id) => {
        setChosenProjectId(id);
        setView("feed");
        setNewExperiment(null);
        setNavOpen(false);
        onClearExperiment();
      }}
      onSelectExperiment={selectExperiment}
      onSelectView={(next) => {
        setView(next);
        setNewExperiment(null);
        setNavOpen(false);
      }}
      onAddProject={(input) => addProjectMutation.mutateAsync(input)}
      addingProject={addProjectMutation.isPending}
      addProjectError={addProjectMutation.error}
      onNewExperiment={() => {
        setNewExperiment({});
        setNavOpen(false);
      }}
    />
  );

  const inspector = (
    <ResearchInspector
      experiment={experiment}
      parent={detail?.parent}
      project={project}
      runs={runs}
      papers={detail?.papers ?? []}
      running={sending || working}
      onNewChild={() => {
        setNewExperiment({ parentId: experiment?.id });
        setInspectorOpen(false);
      }}
      onRun={() =>
        experiment &&
        send(
          `Run the experiment command \`${experiment.command}\` on its branch and record the run.`,
        )
      }
    />
  );

  let center: ReactNode;
  if (newExperiment && project) {
    const parent = experiments.find((e) => e.id === newExperiment.parentId);
    center = (
      <NewExperimentForm
        key={newExperiment.parentId ?? "root"}
        projectId={project.id}
        parent={parent}
        onCreate={(input) => createExperimentMutation.mutate(input)}
        onCancel={() => setNewExperiment(null)}
        creating={createExperimentMutation.isPending}
        error={createExperimentMutation.error}
      />
    );
  } else if (view !== "feed" && projectDetail) {
    center =
      view === "compare" ? (
        <CompareView
          detail={projectDetail}
          onSelectExperiment={selectExperiment}
        />
      ) : view === "literature" ? (
        <LiteratureView detail={projectDetail} />
      ) : (
        <ComputeView detail={projectDetail} />
      );
  } else if (!project) {
    center = (
      <EmptyState
        title="Add a research project"
        description="A project is a folder on this machine. Each experiment in it gets its own git branch."
      />
    );
  } else if (!experiment) {
    center = (
      <EmptyState
        title="Start an experiment"
        description="Describe what to test below, or create a baseline with the + beside the experiment tree."
      />
    );
  } else {
    center = (
      <>
        {timeline.length === 0 && pendingRequests.length === 0 && !working ? (
          <EmptyState
            title="Experiment ready"
            description="Message the team to refine the hypothesis, run the command or look for papers."
          />
        ) : (
          <BuildMissionFeed
            timeline={timeline}
            agentsById={agentsById}
            pendingRequests={pendingRequests}
            conversationKey={researchKeys.conversation(conversationId ?? "")}
            working={working}
            sessionTitle={experiment.title}
          />
        )}
        {liveRun ? (
          <ComparisonCard
            rows={comparisonRows}
            activeRun={liveRun}
            selectedId={experiment.id}
            percent
          />
        ) : null}
      </>
    );
  }

  return (
    <div className="grid h-full min-h-0 grid-cols-1 lg:grid-cols-[17rem_minmax(0,1fr)_20rem]">
      {compact ? (
        <>
          <Sheet open={navOpen} onOpenChange={setNavOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <SheetHeading
                title="Projects"
                onClose={() => setNavOpen(false)}
              />
              <nav
                aria-label="Research projects"
                className="flex min-h-0 flex-1 flex-col"
              >
                {nav}
              </nav>
            </SheetContent>
          </Sheet>
          <Sheet open={inspectorOpen} onOpenChange={setInspectorOpen}>
            <SheetContent side="right" showCloseButton={false} size="sm">
              <SheetHeading
                title="Experiment"
                onClose={() => setInspectorOpen(false)}
              />
              <ScrollArea className="min-h-0 flex-1">
                <aside aria-label="Experiment">{inspector}</aside>
              </ScrollArea>
            </SheetContent>
          </Sheet>
        </>
      ) : (
        <nav
          aria-label="Research projects"
          className="flex min-h-0 flex-col border-r border-hair"
        >
          {nav}
        </nav>
      )}

      <section aria-label="Team chat" className="flex min-h-0 flex-col">
        <header className="flex min-h-13 shrink-0 items-center gap-3 px-4 py-2">
          {compact ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Show projects"
              onClick={() => setNavOpen(true)}
            >
              <QuietIcon name="list" />
            </Button>
          ) : null}
          <h1 className="min-w-0 flex-1 truncate text-base font-medium">
            Research{project ? ` · ${project.name}` : ""}
          </h1>
          {compact ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Show experiment"
              onClick={() => setInspectorOpen(true)}
            >
              <QuietIcon name="panelR" />
            </Button>
          ) : null}
        </header>

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 px-4 pt-2 pb-6">
            <ErrorNotice error={error} />
            {center}
          </div>
        </ScrollArea>

        <div className="shrink-0 px-4 pt-1 pb-4">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-1.5">
            <p className="flex items-center gap-1.5 px-1 text-xs text-subtle-foreground">
              <Users
                className="size-3.5 shrink-0 text-icon"
                aria-hidden="true"
              />
              Dino reads your message and brings in the research team.
            </p>
            <Composer
              label="Message the team"
              placeholder={
                working
                  ? "Steer the running experiment…"
                  : "Message the team, or @mention a bot…"
              }
              value={composerText}
              onValueChange={setComposerText}
              onSubmit={() => send(composerText.trim())}
              sendLabel={working ? "Steer" : "Send"}
              sending={sending}
              canSubmit={Boolean(project) && Boolean(composerText.trim())}
              rows={2}
            />
          </div>
        </div>
      </section>

      {compact ? null : (
        <div className="flex min-h-0 flex-col border-l border-hair">
          <ScrollArea className="min-h-0 flex-1">
            <aside aria-label="Experiment">{inspector}</aside>
          </ScrollArea>
        </div>
      )}
    </div>
  );
}
