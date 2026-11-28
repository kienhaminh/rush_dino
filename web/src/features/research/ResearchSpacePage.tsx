import type { ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Users } from "lucide-react";
import { useNavigate, useParams } from "react-router-dom";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { BuildMissionFeed } from "@/components/spaces/BuildMissionFeed";
import { Button } from "@/components/ui/button";
import { Composer } from "@/components/ui/composer";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent } from "@/components/ui/sheet";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { useIsMobile } from "@/hooks/use-mobile";
import { researchKeys } from "./api";
import { ComparisonCard } from "./ResearchCharts";
import { ResearchGate, ResearchSheetHeading } from "./ResearchGate";
import { ResearchInspector } from "./ResearchInspector";
import { ResearchNav } from "./ResearchNav";
import {
  CompareView,
  ComputeView,
  LiteratureView,
  NewExperimentForm,
} from "./ResearchProjectViews";
import { useResearchWorkspace } from "./useResearchWorkspace";

const SPACE_ID = "research";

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
          <ResearchGate
            error={installMutation.error}
            title="Research Space is not installed"
            description="Install the built-in Research Space to run experiments on their own branches and track runs, metrics and papers with your team."
            action="Install Research"
            pending={installMutation.isPending}
            onAction={() => installMutation.mutate()}
          />
        ) : !space.enabled ? (
          <ResearchGate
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

function ResearchWorkspace({
  experimentId,
  onSelectExperiment,
  onClearExperiment,
}: {
  experimentId?: string;
  onSelectExperiment: (id: string) => void;
  onClearExperiment: () => void;
}) {
  const compact = useIsMobile(1024);
  const ws = useResearchWorkspace({
    experimentId,
    onSelectExperiment,
    onClearExperiment,
  });

  const nav = (
    <ResearchNav
      projects={ws.projects}
      project={ws.project}
      experiments={ws.experiments}
      activeExperimentId={ws.experiment?.id}
      view={ws.newExperiment ? "compare" : ws.view}
      onSelectProject={(id) => {
        ws.setChosenProjectId(id);
        ws.setView("feed");
        ws.setNewExperiment(null);
        ws.setNavOpen(false);
        onClearExperiment();
      }}
      onSelectExperiment={ws.selectExperiment}
      onSelectView={(next) => {
        ws.setView(next);
        ws.setNewExperiment(null);
        ws.setNavOpen(false);
      }}
      onAddProject={(input) => ws.addProjectMutation.mutateAsync(input)}
      addingProject={ws.addProjectMutation.isPending}
      addProjectError={ws.addProjectMutation.error}
      onNewExperiment={() => {
        ws.setNewExperiment({});
        ws.setNavOpen(false);
      }}
    />
  );

  const inspector = (
    <ResearchInspector
      experiment={ws.experiment}
      parent={ws.detail?.parent}
      project={ws.project}
      runs={ws.runs}
      papers={ws.detail?.papers ?? []}
      running={ws.sending || ws.working}
      onNewChild={() => {
        ws.setNewExperiment({ parentId: ws.experiment?.id });
        ws.setInspectorOpen(false);
      }}
      onRun={() =>
        ws.experiment &&
        ws.send(
          `Run the experiment command \`${ws.experiment.command}\` on its branch and record the run.`,
        )
      }
    />
  );

  let center: ReactNode;
  if (ws.newExperiment && ws.project) {
    const parent = ws.experiments.find(
      (e) => e.id === ws.newExperiment?.parentId,
    );
    center = (
      <NewExperimentForm
        key={ws.newExperiment.parentId ?? "root"}
        projectId={ws.project.id}
        parent={parent}
        onCreate={(input) => ws.createExperimentMutation.mutate(input)}
        onCancel={() => ws.setNewExperiment(null)}
        creating={ws.createExperimentMutation.isPending}
        error={ws.createExperimentMutation.error}
      />
    );
  } else if (ws.view !== "feed" && ws.projectDetail) {
    center =
      ws.view === "compare" ? (
        <CompareView
          detail={ws.projectDetail}
          onSelectExperiment={ws.selectExperiment}
        />
      ) : ws.view === "literature" ? (
        <LiteratureView detail={ws.projectDetail} />
      ) : (
        <ComputeView detail={ws.projectDetail} />
      );
  } else if (!ws.project) {
    center = (
      <EmptyState
        title="Add a research project"
        description="A project is a folder on this machine. Each experiment in it gets its own git branch."
      />
    );
  } else if (!ws.experiment) {
    center = (
      <EmptyState
        title="Start an experiment"
        description="Describe what to test below, or create a baseline with the + beside the experiment tree."
      />
    );
  } else {
    center = (
      <>
        {ws.timeline.length === 0 &&
        ws.pendingRequests.length === 0 &&
        !ws.working ? (
          <EmptyState
            title="Experiment ready"
            description="Message the team to refine the hypothesis, run the command or look for papers."
          />
        ) : (
          <BuildMissionFeed
            timeline={ws.timeline}
            agentsById={ws.agentsById}
            pendingRequests={ws.pendingRequests}
            conversationKey={researchKeys.conversation(ws.conversationId ?? "")}
            working={ws.working}
            sessionTitle={ws.experiment.title}
          />
        )}
        {ws.liveRun ? (
          <ComparisonCard
            rows={ws.comparisonRows}
            activeRun={ws.liveRun}
            selectedId={ws.experiment.id}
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
          <Sheet open={ws.navOpen} onOpenChange={ws.setNavOpen}>
            <SheetContent side="left" showCloseButton={false} size="sm">
              <ResearchSheetHeading
                title="Projects"
                onClose={() => ws.setNavOpen(false)}
              />
              <nav
                aria-label="Research projects"
                className="flex min-h-0 flex-1 flex-col"
              >
                {nav}
              </nav>
            </SheetContent>
          </Sheet>
          <Sheet open={ws.inspectorOpen} onOpenChange={ws.setInspectorOpen}>
            <SheetContent side="right" showCloseButton={false} size="sm">
              <ResearchSheetHeading
                title="Experiment"
                onClose={() => ws.setInspectorOpen(false)}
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
              onClick={() => ws.setNavOpen(true)}
            >
              <QuietIcon name="list" />
            </Button>
          ) : null}
          <h1 className="min-w-0 flex-1 truncate text-base font-medium">
            Research{ws.project ? ` · ${ws.project.name}` : ""}
          </h1>
          {compact ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Show experiment"
              onClick={() => ws.setInspectorOpen(true)}
            >
              <QuietIcon name="panelR" />
            </Button>
          ) : null}
        </header>

        <ScrollArea className="min-h-0 flex-1">
          <div className="mx-auto flex w-full max-w-3xl flex-col gap-3 px-4 pt-2 pb-6">
            <ErrorNotice error={ws.error} />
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
                ws.working
                  ? "Steer the running experiment…"
                  : "Message the team, or @mention a bot…"
              }
              value={ws.composerText}
              onValueChange={ws.setComposerText}
              onSubmit={() => ws.send(ws.composerText.trim())}
              sendLabel={ws.working ? "Steer" : "Send"}
              sending={ws.sending}
              canSubmit={Boolean(ws.project) && Boolean(ws.composerText.trim())}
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
