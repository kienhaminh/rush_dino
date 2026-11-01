import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent, EmptyState } from "../../components/AsyncContent";
import { experimentKeys, experimentsApi } from "./api";
import { ExperimentDetail } from "./ExperimentDetail";
import { CreateExperimentDialog } from "./ExperimentDialogs";

export function ExperimentsPage() {
  const { id = "" } = useParams();
  const [creating, setCreating] = useState(false);
  const list = useQuery({
    queryKey: experimentKeys.list(),
    queryFn: ({ signal }) => experimentsApi.list(signal),
  });
  const items = list.data?.items ?? [];
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col md:flex-row">
      <nav
        aria-label="Experiments"
        className={`min-h-0 flex-col md:flex md:w-64 md:shrink-0 md:border-r ${id ? "hidden" : "flex flex-1 md:flex-none"}`}
      >
        <div className="flex shrink-0 items-center gap-2 px-4 pt-4 pb-2">
          <h2 className="text-sm font-semibold">Experiments</h2>
          {list.data ? (
            <span className="text-xs text-muted-foreground">
              {items.length}
            </span>
          ) : null}
          <Button
            className="ml-auto"
            variant="ghost"
            size="icon-sm"
            aria-label="New experiment"
            onClick={() => setCreating(true)}
          >
            <QuietIcon name="plus" />
          </Button>
        </div>
        <ScrollArea
          className="min-h-0 flex-1"
          viewportProps={{ "aria-label": "Experiment list" }}
        >
          <div className="flex flex-col gap-0.5 px-2 pb-4">
            <AsyncContent
              pending={list.isPending}
              error={list.error}
              retry={() => void list.refetch()}
              pendingTitle="Loading experiments…"
              errorTitle="Unable to load experiments"
            >
              {items.length === 0 ? (
                <p className="px-2 py-3 text-sm text-muted-foreground">
                  No experiments yet.
                </p>
              ) : null}
              {items.map((experiment) => (
                <Button
                  key={experiment.id}
                  variant={experiment.id === id ? "tint" : "ghost"}
                  size="row"
                  aria-current={experiment.id === id ? "page" : undefined}
                  render={
                    <Link
                      to={`/experiments/${encodeURIComponent(experiment.id)}`}
                    />
                  }
                >
                  <QuietIcon name="experiment" />
                  <span className="min-w-0 flex-1 truncate">
                    {experiment.name}
                  </span>
                  {experiment.archivedAt ? (
                    <Badge variant="secondary">Archived</Badge>
                  ) : null}
                </Button>
              ))}
            </AsyncContent>
          </div>
        </ScrollArea>
      </nav>
      <ScrollArea
        className={`min-h-0 min-w-0 flex-1 ${id ? "" : "hidden md:block"}`}
        viewportProps={{ tabIndex: 0, "aria-label": "Experiment" }}
      >
        {id ? (
          <ExperimentDetail key={id} id={id} />
        ) : (
          <EmptyState
            title="Compare models on the same inputs"
            description="Pick an experiment, or create one to run an input with several models through the current harness."
          >
            <Button onClick={() => setCreating(true)}>
              <QuietIcon name="plus" data-icon="inline-start" />
              New experiment
            </Button>
          </EmptyState>
        )}
      </ScrollArea>
      {creating ? (
        <CreateExperimentDialog onClose={() => setCreating(false)} />
      ) : null}
    </div>
  );
}
