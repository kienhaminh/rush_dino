import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, MoreHorizontal } from "lucide-react";
import { PageActions } from "@/components/PageActions";
import { QuietIcon } from "@/components/QuietIcon";
import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { workflowKeys, workflowsApi } from "../workflows/api";
import {
  cronApi,
  cronKeys,
  killSwitchApi,
  killSwitchKey,
  type CronJob,
} from "./api";
import {
  automationFilter,
  automationStatus,
  autoPausedNotice,
  describeSchedule,
  filterCounts,
  nextRunText,
  runDots,
  type AutomationFilter,
} from "./automation-model";
import { AutomationEditor } from "./AutomationEditor";
import "./automations.css";

const filters: { value: AutomationFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "active", label: "Active" },
  { value: "paused", label: "Paused" },
];

const dotLabel = {
  ok: "Succeeded",
  error: "Failed",
  blocked: "Blocked",
  running: "Running",
  none: "No run",
};

function RunHistory({ job }: { job: CronJob }) {
  const runs = useQuery({
    queryKey: cronKeys.runs(job.id),
    queryFn: ({ signal }) => cronApi.runs(job.id, 7, signal),
    staleTime: 30_000,
  });
  if (runs.isPending) return <span className="text-muted-foreground">…</span>;
  if (runs.error) return <span className="text-muted-foreground">—</span>;
  const dots = runDots(runs.data.items);
  const latestTask = runs.data.items.find((run) => run.taskId)?.taskId;
  return (
    <span className="flex items-center gap-2">
      <span
        className="automation-dots"
        role="img"
        aria-label={`Last 7 runs: ${dots.map((dot) => dotLabel[dot]).join(", ")}`}
      >
        {dots.map((dot, index) => (
          <i key={index} data-status={dot} title={dotLabel[dot]} />
        ))}
      </span>
      {latestTask ? (
        <Link
          className="text-accent-foreground underline"
          to={`/tasks/${encodeURIComponent(latestTask)}`}
        >
          View task
        </Link>
      ) : null}
    </span>
  );
}

function RunsCell({
  job,
  workflowNames,
}: {
  job: CronJob;
  workflowNames: Map<string, string>;
}) {
  const target = job.target;
  const [kind, detail] =
    target.kind === "workflow_run"
      ? ["Workflow", workflowNames.get(target.workflow_id) ?? ""]
      : target.kind === "task"
        ? ["Task", target.title]
        : ["Agent turn", target.title || target.message];
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      <Badge variant="outline">{kind}</Badge>
      {detail ? (
        <span className="min-w-0 truncate text-muted-foreground" title={detail}>
          {detail}
        </span>
      ) : null}
    </span>
  );
}

export function AutomationsPage() {
  const client = useQueryClient();
  const [filter, setFilter] = useState<AutomationFilter>("all");
  const [creating, setCreating] = useState(false);
  const query = useQuery({
    queryKey: cronKeys.all,
    queryFn: ({ signal }) => cronApi.list(signal),
    refetchInterval: 15_000,
  });
  const workflows = useQuery({
    queryKey: workflowKeys.all,
    queryFn: ({ signal }) => workflowsApi.list(signal),
  });
  const autonomy = useQuery({
    queryKey: killSwitchKey,
    queryFn: ({ signal }) => killSwitchApi.get(signal),
  });
  const masterSwitchOff = Boolean(autonomy.data?.engaged);

  const refresh = () => client.invalidateQueries({ queryKey: cronKeys.all });
  const pause = useMutation({
    mutationFn: (id: string) => cronApi.pause(id),
    onSuccess: refresh,
  });
  const resume = useMutation({
    mutationFn: (id: string) => cronApi.resume(id),
    onSuccess: refresh,
  });
  const run = useMutation({
    mutationFn: (id: string) => cronApi.run(id),
    onSettled: refresh,
  });
  const busy = pause.isPending || resume.isPending || run.isPending;
  const actionError = pause.error ?? resume.error ?? run.error;

  const jobs = useMemo(() => query.data?.items ?? [], [query.data?.items]);
  const counts = filterCounts(jobs);
  const visible = jobs.filter(
    (job) => filter === "all" || automationFilter(job) === filter,
  );
  const autoPaused = jobs.filter((job) => job.pausedReason);
  const workflowNames = useMemo(
    () =>
      new Map(
        (workflows.data?.items ?? []).map((workflow) => [
          workflow.workflowId,
          workflow.objective,
        ]),
      ),
    [workflows.data?.items],
  );
  const now = query.dataUpdatedAt;

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Automations",
        className: "page automations-page",
        role: "region",
      }}
    >
      <PageActions>
        <Button type="button" onClick={() => setCreating(true)}>
          <QuietIcon name="plus" data-icon="inline-start" />
          New automation
        </Button>
      </PageActions>

      <div className="collection-toolbar">
        <Tabs
          value={filter}
          onValueChange={(value) => setFilter(value as AutomationFilter)}
        >
          <TabsList aria-label="Filter automations">
            {filters.map((item) => (
              <TabsTrigger key={item.value} value={item.value}>
                {item.label}
                <span className="text-muted-foreground tabular-nums">
                  {counts[item.value]}
                </span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </div>

      <div className="flex flex-col gap-3">
        {autoPaused.map((job) => (
          <Alert appearance="inline" key={job.id} variant="destructive">
            <AlertCircle />
            <AlertDescription>{autoPausedNotice(job)}</AlertDescription>
            <AlertAction>
              <Button
                size="sm"
                type="button"
                variant="outline"
                disabled={busy}
                onClick={() => resume.mutate(job.id)}
              >
                {resume.isPending && resume.variables === job.id
                  ? "Resuming…"
                  : "Resume"}
              </Button>
            </AlertAction>
          </Alert>
        ))}
        <ErrorNotice error={actionError} />
      </div>

      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
        pendingTitle="Loading automations…"
        errorTitle="Unable to load automations"
      >
        {visible.length ? (
          <Table className="min-w-[720px] table-fixed">
            <colgroup>
              <col className="w-[24%]" />
              <col className="w-[26%]" />
              <col className="w-[20%]" />
              <col className="w-[13%]" />
              <col className="w-[12%]" />
              <col className="w-10" />
            </colgroup>
            <TableHeader>
              <TableRow>
                <TableHead>Name</TableHead>
                <TableHead>Runs</TableHead>
                <TableHead>Schedule</TableHead>
                <TableHead>Next run</TableHead>
                <TableHead>Last 7</TableHead>
                <TableHead>
                  <span className="sr-only">Actions</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {visible.map((job) => {
                const status = automationStatus(job, masterSwitchOff);
                const paused = automationFilter(job) === "paused";
                return (
                  <TableRow key={job.id}>
                    <TableCell>
                      <span
                        className="block truncate font-medium"
                        title={job.name}
                      >
                        {job.name}
                      </span>
                    </TableCell>
                    <TableCell>
                      <RunsCell job={job} workflowNames={workflowNames} />
                    </TableCell>
                    <TableCell>
                      <span className="block truncate">
                        {describeSchedule(job.schedule)}
                      </span>
                    </TableCell>
                    <TableCell>
                      {status ? (
                        <Badge
                          variant={status.tone}
                          title={job.lastError ?? undefined}
                        >
                          {status.label}
                        </Badge>
                      ) : (
                        <span
                          className="text-muted-foreground"
                          title={job.nextRunAt ?? undefined}
                        >
                          {nextRunText(job.nextRunAt, now)}
                        </span>
                      )}
                    </TableCell>
                    <TableCell>
                      <RunHistory job={job} />
                    </TableCell>
                    <TableCell>
                      <DropdownMenu>
                        <DropdownMenuTrigger
                          render={
                            <Button
                              size="icon-sm"
                              type="button"
                              variant="ghost"
                              aria-label={`Actions for ${job.name}`}
                            />
                          }
                        >
                          <MoreHorizontal />
                        </DropdownMenuTrigger>
                        <DropdownMenuContent>
                          <DropdownMenuItem
                            disabled={busy || job.state === "running"}
                            onClick={() => run.mutate(job.id)}
                          >
                            Run now
                          </DropdownMenuItem>
                          {paused ? (
                            <DropdownMenuItem
                              disabled={busy}
                              onClick={() => resume.mutate(job.id)}
                            >
                              Resume
                            </DropdownMenuItem>
                          ) : (
                            <DropdownMenuItem
                              disabled={busy}
                              onClick={() => pause.mutate(job.id)}
                            >
                              Pause
                            </DropdownMenuItem>
                          )}
                        </DropdownMenuContent>
                      </DropdownMenu>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        ) : (
          <EmptyState
            title={
              jobs.length ? `No ${filter} automations` : "Nothing scheduled yet"
            }
            description={
              jobs.length
                ? "Switch the filter to see the rest."
                : "An automation runs a prompt on a schedule and reports back."
            }
          >
            {jobs.length ? (
              <Button variant="outline" onClick={() => setFilter("all")}>
                Show all
              </Button>
            ) : (
              <Button variant="outline" onClick={() => setCreating(true)}>
                Create an automation
              </Button>
            )}
          </EmptyState>
        )}
      </AsyncContent>
      {creating ? (
        <AutomationEditor onClose={() => setCreating(false)} />
      ) : null}
    </ScrollArea>
  );
}
