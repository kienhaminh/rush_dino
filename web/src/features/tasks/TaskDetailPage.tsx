import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ExternalLink, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { projectsApi, projectKeys } from "../projects/api";
import {
  workflowKeys,
  workflowsApi,
  type NodeValidationReport,
  type WorkflowAttempt,
  type WorkflowGraph,
  type WorkflowNode,
} from "../workflows/api";
import { MarkdownContent } from "../chat/MarkdownContent";
import { processKeys, processesApi } from "../processes/api";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type TaskDetail,
  type TaskPhase,
  type TaskState,
  type TaskWorkflowBatch,
} from "./api";
import { TaskEditor } from "./TaskEditor";
import { DoneWhen, PreparationPanel } from "./PreparationPanel";
import { TaskPrototypes } from "../environments/PrototypeCard";
import { readableError } from "../../lib/http";

function taskStateLabel(state: TaskState) {
  const labels: Record<TaskState, string> = {
    draft: "Draft",
    planning: "Planning",
    running: "Running",
    needs_attention: "Needs attention",
    completed: "Completed",
    cancelling: "Cancelling",
    cancelled: "Cancelled",
  };
  return labels[state];
}

function taskStateVariant(
  state: TaskState,
): "default" | "secondary" | "outline" | "destructive" {
  if (state === "completed") return "secondary";
  if (state === "needs_attention") return "destructive";
  if (state === "planning" || state === "running") return "default";
  return "outline";
}

function displayTime(value?: string | null) {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.valueOf()) ? value : date.toLocaleString();
}

function humanize(value: string) {
  return value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll(/[_.-]+/g, " ")
    .replace(/^\s+|\s+$/g, "")
    .replace(/^\w/, (character) => character.toUpperCase());
}

function parseOutput(value: string | null | undefined): unknown {
  if (value == null || value === "") return null;
  try {
    return JSON.parse(value) as unknown;
  } catch {
    return value;
  }
}

function TaskValue({ value }: { value: unknown }) {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    const entries = Object.entries(value as Record<string, unknown>);
    return entries.length ? (
      <dl className="space-y-3">
        {entries.map(([key, item]) => (
          <div key={key} className="min-w-0">
            <dt className="text-xs font-medium text-muted-foreground">
              {humanize(key)}
            </dt>
            <dd className="mt-1 min-w-0">
              <TaskValue value={item} />
            </dd>
          </div>
        ))}
      </dl>
    ) : (
      <p className="text-sm text-muted-foreground">No result details.</p>
    );
  }
  if (Array.isArray(value)) {
    return value.length ? (
      <ul className="list-disc space-y-2 pl-5">
        {value.map((item, index) => (
          <li key={index} className="min-w-0">
            <TaskValue value={item} />
          </li>
        ))}
      </ul>
    ) : (
      <p className="text-sm text-muted-foreground">No items.</p>
    );
  }
  if (typeof value === "string") {
    return <MarkdownContent content={value} className="text-sm" />;
  }
  if (typeof value === "boolean") return <span>{value ? "Yes" : "No"}</span>;
  if (typeof value === "number") return <span>{value}</span>;
  return <span className="text-sm text-muted-foreground">No output yet.</span>;
}

export function TaskDetailPage() {
  const { id = "" } = useParams<{ id: string }>();
  const client = useQueryClient();
  const [commandError, setCommandError] = useState("");
  const [editing, setEditing] = useState(false);
  const queryKey = taskKeys.detail(id);
  const task = useQuery({
    queryKey,
    queryFn: ({ signal }) => tasksApi.get(id, signal),
    enabled: Boolean(id),
    refetchInterval: (query) =>
      query.state.data &&
      ["planning", "running", "cancelling"].includes(query.state.data.state)
        ? 2000
        : false,
  });
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
    enabled: editing,
  });
  const command = useMutation({
    mutationFn: ({
      detail,
      action,
    }: {
      detail: TaskDetail;
      action: "start" | "cancel" | "resume";
    }) =>
      tasksApi.command(detail.id, {
        action,
        commandId: newTaskCommandId(),
        expectedVersion: detail.version,
      }),
    onMutate: () => {
      setCommandError("");
    },
    onError: (error) => {
      setCommandError(
        error instanceof Error ? error.message : "Unable to update this task.",
      );
    },
    onSuccess: (updated) => client.setQueryData(queryKey, updated),
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey }),
        client.invalidateQueries({ queryKey: taskKeys.all }),
      ]);
    },
  });

  const projectName = task.data
    ? projects.data?.items.find(
        (project) => project.id === task.data?.projectId,
      )?.name
    : undefined;
  const detail = task.data;
  const preparing = Boolean(
    detail?.preparation &&
    !["approved", "cancelled"].includes(detail.preparation.state),
  );
  const awaitsOperator =
    preparing &&
    ["asking", "proposed"].includes(detail?.preparation?.state ?? "");
  const action =
    detail?.state === "draft"
      ? "start"
      : detail?.state === "needs_attention" && !awaitsOperator
        ? "resume"
        : null;
  const actionLabel = action === "start" ? "Start task" : "Resume task";
  const canCancel = Boolean(
    detail && !["cancelling", "completed", "cancelled"].includes(detail.state),
  );

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label="Task details"
    >
      <div className="feature-page-header">
        <Link
          className="inline-flex h-8 items-center gap-1 rounded-lg border bg-background px-3 text-sm font-medium outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          to="/inbox"
        >
          <ArrowLeft className="size-4" aria-hidden="true" />
          Tasks
        </Link>
        {detail ? (
          <>
            <h1
              className="min-w-0 flex-1 truncate text-lg font-semibold"
              title={detail.title}
            >
              {detail.title}
            </h1>
            <Badge variant={taskStateVariant(detail.state)}>
              {taskStateLabel(detail.state)}
            </Badge>
            {detail.state === "draft" ? (
              <Button
                size="sm"
                variant="outline"
                onClick={() => setEditing(true)}
              >
                Edit draft
              </Button>
            ) : null}
            {action ? (
              <Button
                size="sm"
                variant="default"
                disabled={command.isPending}
                onClick={() => command.mutate({ detail, action })}
              >
                {command.isPending && command.variables?.action === action ? (
                  <Spinner data-icon="inline-start" />
                ) : null}
                {command.isPending && command.variables?.action === action
                  ? action === "start"
                    ? "Starting…"
                    : "Resuming…"
                  : actionLabel}
              </Button>
            ) : null}
            {canCancel ? (
              <Button
                size="sm"
                variant="outline"
                disabled={command.isPending}
                onClick={() => command.mutate({ detail, action: "cancel" })}
              >
                {command.isPending && command.variables?.action === "cancel" ? (
                  <Spinner data-icon="inline-start" />
                ) : null}
                {command.isPending && command.variables?.action === "cancel"
                  ? "Cancelling…"
                  : "Cancel task"}
              </Button>
            ) : null}
          </>
        ) : null}
      </div>
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Task details content" }}
      >
        <div className="mx-auto flex w-full max-w-5xl flex-col gap-5 p-4 md:p-6">
          {task.isPending ? (
            <div
              role="status"
              className="flex items-center gap-2 py-8 text-sm text-muted-foreground"
            >
              <Spinner /> Loading task…
            </div>
          ) : null}
          {task.error ? (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/40 bg-destructive/5 p-4 text-sm"
            >
              <span>Unable to load this task.</span>
              <Button
                variant="outline"
                size="sm"
                onClick={() => void task.refetch()}
              >
                <RefreshCw data-icon="inline-start" /> Retry
              </Button>
            </div>
          ) : null}
          {commandError ? (
            <div
              role="alert"
              className="rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm text-destructive"
            >
              {commandError}
            </div>
          ) : null}
          {projects.error ? (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm"
            >
              <span>Project details could not be loaded.</span>
              <Button
                size="sm"
                variant="outline"
                onClick={() => void projects.refetch()}
              >
                Retry
              </Button>
            </div>
          ) : null}
          {detail ? (
            <>
              <PreparationPanel task={detail} />
              {preparing ? (
                <section className="space-y-2 rounded-lg border bg-card p-4">
                  <h2 className="font-semibold">Idea</h2>
                  <p className="text-sm text-muted-foreground">
                    {projectName ?? "Project"} · Updated{" "}
                    {displayTime(detail.updatedAt)}
                  </p>
                  <p className="whitespace-pre-wrap text-sm">
                    {detail.preparation?.idea}
                  </p>
                  {detail.reason && !awaitsOperator ? (
                    <p className="rounded-md bg-muted/60 p-3 text-sm">
                      <span className="font-medium">Task status: </span>
                      {detail.reason}
                    </p>
                  ) : null}
                </section>
              ) : (
                <section className="space-y-4 rounded-lg border bg-card p-4">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <h2 className="font-semibold">Request</h2>
                      <p className="mt-1 text-sm text-muted-foreground">
                        {projectName ?? "Project"} · Updated{" "}
                        {displayTime(detail.updatedAt)}
                      </p>
                    </div>
                    {detail.currentProcessName ? (
                      <Badge variant="outline">
                        Current Workflow · {detail.currentProcessName}
                      </Badge>
                    ) : null}
                    <Badge variant="outline">
                      Workflow selection ·{" "}
                      {humanize(detail.workflowSelection ?? "auto")}
                    </Badge>
                  </div>
                  <p className="whitespace-pre-wrap text-sm">
                    {detail.request}
                  </p>
                  <div className="space-y-2 text-sm">
                    <h3 className="font-medium">Done when</h3>
                    <DoneWhen
                      criteria={detail.criteria}
                      checked={detail.state === "completed"}
                    />
                    {detail.state === "completed" ? (
                      <p className="text-muted-foreground">
                        Rex checked the result against Done when. The task is
                        done.
                      </p>
                    ) : null}
                  </div>
                  {detail.reason ? (
                    <p className="rounded-md bg-muted/60 p-3 text-sm">
                      <span className="font-medium">Task status: </span>
                      {detail.reason.replaceAll("_", " ")}
                    </p>
                  ) : null}
                  {detail.result ? (
                    <section className="space-y-2 border-t pt-4">
                      <h3 className="font-medium">Task result</h3>
                      <div className="rounded-lg bg-muted/40 p-3">
                        <TaskValue value={parseOutput(detail.result)} />
                      </div>
                    </section>
                  ) : null}
                </section>
              )}
              <TaskPrototypes taskId={detail.id} />
              <section className="space-y-3">
                <div className="flex flex-wrap items-end justify-between gap-2">
                  <div>
                    <h2 className="text-lg font-semibold">Phase history</h2>
                    <p className="text-sm text-muted-foreground">
                      Each phase uses a saved Workflow snapshot and its
                      generated steps.
                    </p>
                  </div>
                  <span className="text-sm text-muted-foreground">
                    {detail.phases.length}{" "}
                    {detail.phases.length === 1 ? "phase" : "phases"}
                  </span>
                </div>
                {detail.phases.length ? (
                  <div className="space-y-4">
                    {detail.phases.map((phase) => (
                      <TaskPhaseCard key={phase.id} phase={phase} />
                    ))}
                  </div>
                ) : (
                  <div className="rounded-lg border border-dashed p-5 text-sm text-muted-foreground">
                    {detail.state === "draft"
                      ? "No phase has started yet."
                      : preparing
                        ? "Phase 1 starts when you approve the proposal."
                        : "The first Workflow will appear here when planning begins."}
                  </div>
                )}
                {detail.state === "needs_attention" && !preparing ? (
                  <p className="text-sm text-muted-foreground">
                    Review any interrupted child execution in its audit page and
                    reconcile its result before resuming.
                  </p>
                ) : null}
                {editing && (!projects.data || !processes.data) ? (
                  <div
                    role={
                      projects.error || processes.error ? "alert" : "status"
                    }
                    className="flex flex-wrap items-center gap-3 rounded-lg border p-3 text-sm"
                  >
                    <span>
                      {projects.error || processes.error
                        ? "Unable to load projects or Workflows for the draft editor."
                        : "Loading projects and Workflows…"}
                    </span>
                    {projects.error || processes.error ? (
                      <Button
                        size="sm"
                        variant="outline"
                        onClick={() => {
                          void projects.refetch();
                          void processes.refetch();
                        }}
                      >
                        Retry
                      </Button>
                    ) : (
                      <Spinner />
                    )}
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => setEditing(false)}
                    >
                      Close
                    </Button>
                  </div>
                ) : null}
              </section>
            </>
          ) : null}
        </div>
      </ScrollArea>
      {editing && detail && projects.data && processes.data ? (
        <TaskEditor
          detail={detail}
          projects={projects.data.items}
          processes={processes.data.items}
          onClose={() => setEditing(false)}
          onSaved={async () => {
            setEditing(false);
            await Promise.all([
              client.invalidateQueries({ queryKey }),
              client.invalidateQueries({ queryKey: taskKeys.all }),
            ]);
          }}
        />
      ) : null}
    </section>
  );
}

function TaskPhaseCard({ phase }: { phase: TaskPhase }) {
  const planning = !phase.process && phase.state === "planning";
  const batches: TaskWorkflowBatch[] = phase.batches?.length
    ? phase.batches
    : phase.workflowId
      ? [
          {
            ordinal: 1,
            workflowId: phase.workflowId,
            state: phase.state,
            summary: phase.summary,
          },
        ]
      : [];

  return (
    <article className="min-w-0 space-y-4 rounded-lg border bg-card p-4 [overflow-wrap:anywhere]">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <p className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
            Phase {phase.ordinal + 1}
          </p>
          <h3 className="mt-1 text-base font-semibold">
            {phase.process?.name ??
              (planning ? "Selecting Workflow" : "No Workflow selected")}
          </h3>
          {phase.process?.purpose ? (
            <p className="mt-1 text-sm text-muted-foreground">
              {phase.process.purpose}
            </p>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {phase.process?.mode ? (
            <Badge variant="outline">
              {phase.process.mode === "fixed"
                ? "Fixed scripts"
                : "Adaptive scripts"}
            </Badge>
          ) : null}
          <Badge
            variant={
              planning
                ? "default"
                : phase.state === "completed"
                  ? "secondary"
                  : phase.state === "failed"
                    ? "destructive"
                    : "outline"
            }
          >
            {planning ? "Planning" : humanize(phase.state)}
          </Badge>
        </div>
      </div>
      {phase.process ? (
        <section className="space-y-2 border-t pt-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h4 className="text-sm font-medium">
              Workflow snapshot · Version {phase.process.version}
            </h4>
            <span className="text-xs text-muted-foreground">
              Saved {displayTime(phase.process.updatedAt)}
            </span>
          </div>
          <p className="whitespace-pre-wrap text-sm">
            {phase.process.instructions}
          </p>
          {phase.process.graph?.nodes.length ? (
            <WorkflowPlanSummary graph={phase.process.graph} />
          ) : null}
          {phase.process.completionCriteria.length ? (
            <ul className="list-disc space-y-1 pl-5 text-sm text-muted-foreground">
              {phase.process.completionCriteria.map((criterion, index) => (
                <li key={`${index}-${criterion}`}>{criterion}</li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : (
        <p
          role="status"
          className="border-t pt-3 text-sm text-muted-foreground"
        >
          {planning
            ? "The planner is choosing the Workflow for this phase."
            : "No Workflow was selected for this phase."}
        </p>
      )}
      {phase.summary ? (
        <p className="rounded-md bg-muted/40 p-3 text-sm">{phase.summary}</p>
      ) : null}
      {batches.length ? (
        <section className="space-y-3 border-t pt-3">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h4 className="text-sm font-medium">
                {phase.process?.mode === "adaptive"
                  ? "Script batches"
                  : "Workflow steps"}
              </h4>
              {phase.process?.mode === "adaptive" ? (
                <p className="text-xs text-muted-foreground">
                  Batches are added as the planner follows new evidence.
                </p>
              ) : null}
            </div>
            <span className="text-xs text-muted-foreground">
              {batches.length} {batches.length === 1 ? "batch" : "batches"}
            </span>
          </div>
          {batches.map((batch) => (
            <TaskWorkflowBatchCard
              key={`${batch.ordinal}-${batch.workflowId}`}
              batch={batch}
            />
          ))}
        </section>
      ) : phase.process || planning ? (
        <p className="text-sm text-muted-foreground">
          Workflow steps will appear here when the first batch is admitted.
        </p>
      ) : null}
    </article>
  );
}

function schemaFieldNames(schema: unknown) {
  if (!schema || typeof schema !== "object") return [] as string[];
  const properties = (schema as { properties?: Record<string, unknown> })
    .properties;
  return properties && typeof properties === "object"
    ? Object.keys(properties)
    : [];
}

function WorkflowPlanSummary({ graph }: { graph: WorkflowGraph }) {
  return (
    <section className="space-y-2 rounded-lg border bg-muted/10 p-3">
      <h5 className="text-sm font-medium">Script plan</h5>
      <ol className="space-y-2">
        {graph.nodes.map((node, index) => (
          <li key={node.id} className="rounded-md bg-background p-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs text-muted-foreground">
                {index + 1}.
              </span>
              <span className="text-sm font-medium">
                {node.id.replaceAll("_", " ")}
              </span>
              <Badge variant="outline">
                {node.capability === "script"
                  ? "Script"
                  : humanize(node.capability)}
              </Badge>
            </div>
            <p className="mt-1 whitespace-pre-wrap text-sm text-muted-foreground">
              {node.instructions}
            </p>
            <p className="mt-2 text-xs text-muted-foreground">
              Depends on{" "}
              {node.dependsOn.length
                ? node.dependsOn.map((id) => id.replaceAll("_", " ")).join(", ")
                : "Task context"}
              {" · "}Inputs:{" "}
              {schemaFieldNames(node.inputSchema).join(", ") || "none"}
              {" · "}Outputs:{" "}
              {schemaFieldNames(node.outputSchema).join(", ") || "none"}
            </p>
            {node.validator?.criteria.length ? (
              <ul className="mt-1 list-disc pl-5 text-xs text-muted-foreground">
                {node.validator.criteria.map((criterion) => (
                  <li key={criterion}>{criterion}</li>
                ))}
              </ul>
            ) : null}
          </li>
        ))}
      </ol>
      {graph.validator?.criteria.length ? (
        <section className="border-t pt-2">
          <h6 className="text-xs font-medium">Workflow validation</h6>
          <ul className="mt-1 list-disc pl-5 text-xs text-muted-foreground">
            {graph.validator.criteria.map((criterion) => (
              <li key={criterion}>{criterion}</li>
            ))}
          </ul>
        </section>
      ) : null}
    </section>
  );
}

function TaskWorkflowBatchCard({ batch }: { batch: TaskWorkflowBatch }) {
  const child = useQuery({
    queryKey: workflowKeys.detail(batch.workflowId),
    queryFn: ({ signal }) => workflowsApi.get(batch.workflowId, signal),
    enabled: Boolean(batch.workflowId),
    refetchInterval: (query) =>
      query.state.data &&
      ["queued", "executing", "cancelling"].includes(query.state.data.state)
        ? 2000
        : false,
  });
  const workflow = child.data;
  const graph = batch.graph ?? workflow?.graph;
  const attempts = batch.attempts ?? workflow?.attempts ?? [];
  const attemptsByNode = graph
    ? graph.nodes.map((node) => {
        const nodeAttempts = attempts
          .filter((attempt) => attempt.nodeId === node.id)
          .filter(
            (attempt) =>
              Boolean(batch.attempts) ||
              !workflow ||
              attempt.revisionId === workflow.revisionId,
          )
          .sort((left, right) => left.ordinal - right.ordinal);
        return { node, attempt: nodeAttempts.at(-1) };
      })
    : [];

  const steps = attemptsByNode.filter(({ node }) => !node.id.startsWith("__"));
  const succeeded = steps.filter(
    ({ attempt }) => attempt?.status === "succeeded",
  ).length;
  const progress = !steps.length
    ? null
    : succeeded === steps.length
      ? `${steps.length} ${steps.length === 1 ? "step" : "steps"}`
      : `step ${succeeded + 1} of ${steps.length}`;

  return (
    <section className="space-y-3 rounded-lg border p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <p className="text-xs font-medium uppercase tracking-wide text-muted-foreground">
            Batch {batch.ordinal}
            {progress ? ` · ${progress}` : ""}
          </p>
          <p className="text-sm font-medium">
            {batch.summary || graph?.objective || "Script execution"}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Badge
            variant={
              batch.state === "completed"
                ? "secondary"
                : batch.state === "failed"
                  ? "destructive"
                  : "outline"
            }
          >
            {humanize(batch.state || workflow?.state || "queued")}
          </Badge>
          <Link
            className="inline-flex items-center gap-1 text-xs text-primary underline-offset-4 hover:underline"
            to={`/workflows/${encodeURIComponent(batch.workflowId)}`}
          >
            Open execution audit{" "}
            <ExternalLink className="size-3" aria-hidden="true" />
          </Link>
        </div>
      </div>
      {batch.reason ? (
        <p className="text-sm text-muted-foreground">{batch.reason}</p>
      ) : null}
      {child.isPending && !batch.graph ? (
        <p
          className="flex items-center gap-2 text-sm text-muted-foreground"
          role="status"
        >
          <Spinner /> Loading script progress…
        </p>
      ) : null}
      {child.error && !batch.graph ? (
        <div
          role="alert"
          className="flex flex-wrap items-center gap-2 rounded-lg border border-destructive/40 p-3 text-sm"
        >
          <span>Script progress could not be loaded.</span>
          <Button
            variant="outline"
            size="sm"
            onClick={() => void child.refetch()}
          >
            Retry
          </Button>
        </div>
      ) : null}
      {attemptsByNode.length ? (
        <div className="space-y-3">
          {attemptsByNode.map(({ node, attempt }, index) => (
            <GeneratedStep
              key={node.id}
              index={index + 1}
              node={node}
              attempt={attempt}
            />
          ))}
        </div>
      ) : graph ? (
        <p className="text-sm text-muted-foreground">
          No script attempts are available yet.
        </p>
      ) : null}
    </section>
  );
}

function GeneratedStep({
  index,
  node,
  attempt,
}: {
  index: number;
  node: WorkflowNode;
  attempt?: WorkflowAttempt;
}) {
  const status = attempt?.status ?? "pending";
  const badgeVariant =
    status === "succeeded"
      ? "secondary"
      : status === "failed"
        ? "destructive"
        : "outline";
  const readableTitle = node.id.replaceAll("_", " ").trim() || `Step ${index}`;
  const output = parseOutput(attempt?.output);
  return (
    <article className="space-y-2 rounded-lg border p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h5 className="min-w-0 font-medium">{readableTitle}</h5>
        <Badge variant="outline">
          {node.capability === "script" ? "Script" : humanize(node.capability)}
        </Badge>
        <Badge variant={badgeVariant}>{humanize(status)}</Badge>
      </div>
      {node.instructions ? (
        <p className="whitespace-pre-wrap text-sm text-muted-foreground">
          {node.instructions}
        </p>
      ) : null}
      <p className="text-xs text-muted-foreground">
        Depends on{" "}
        {node.dependsOn.length
          ? node.dependsOn.map((id) => id.replaceAll("_", " ")).join(", ")
          : "Task context"}
        {" · "}Inputs: {schemaFieldNames(node.inputSchema).join(", ") || "none"}
        {" · "}Outputs:{" "}
        {schemaFieldNames(node.outputSchema).join(", ") || "none"}
      </p>
      {attempt?.error ? (
        <p className="rounded-md border border-destructive/40 bg-destructive/5 p-2 text-sm text-destructive">
          {readableError(attempt.error)}
        </p>
      ) : null}
      {output !== null ? (
        <section className="space-y-1 border-t pt-2">
          <h6 className="text-xs font-medium text-muted-foreground">
            Latest output
          </h6>
          <div className="min-w-0">
            <TaskValue value={output} />
          </div>
        </section>
      ) : status === "succeeded" ? (
        <p className="text-sm text-muted-foreground">
          This step completed without a saved output.
        </p>
      ) : null}
      {node.validator?.criteria.length ? (
        <section className="space-y-1 border-t pt-2">
          <h6 className="text-xs font-medium text-muted-foreground">
            Step criteria
          </h6>
          <ul className="list-disc pl-5 text-xs text-muted-foreground">
            {node.validator.criteria.map((criterion) => (
              <li key={criterion}>{criterion}</li>
            ))}
          </ul>
        </section>
      ) : null}
      {attempt?.nodeValidation ? (
        <NodeValidation report={attempt.nodeValidation} />
      ) : null}
      {attempt?.scriptExecutions?.length || attempt?.scriptExecutionId ? (
        <details className="border-t pt-2">
          <summary className="cursor-pointer text-xs font-medium">
            Script executions ({attempt.scriptExecutions?.length ?? 1})
          </summary>
          <ul className="mt-2 space-y-1 text-xs text-muted-foreground">
            {(attempt.scriptExecutions?.length
              ? attempt.scriptExecutions
              : [
                  {
                    stage: "script",
                    executionId: attempt.scriptExecutionId ?? "",
                    commandTaskId: undefined,
                    state: status,
                  },
                ]
            ).map((execution) => (
              <li
                key={`${execution.stage}-${execution.executionId}`}
                className="flex flex-wrap gap-x-2"
              >
                <span>{humanize(execution.stage)}</span>
                <span>{humanize(execution.state ?? "unknown")}</span>
                <code>{execution.executionId}</code>
                {execution.commandTaskId && execution.executionId ? (
                  <a
                    className="text-primary underline-offset-4 hover:underline"
                    href={`/api/commands/v1/tasks/${encodeURIComponent(execution.commandTaskId)}/executions/${encodeURIComponent(execution.executionId)}`}
                    target="_blank"
                    rel="noopener"
                  >
                    Inspect execution
                  </a>
                ) : null}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
    </article>
  );
}

function NodeValidation({ report }: { report: NodeValidationReport }) {
  return (
    <section className="space-y-2 border-t pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <h6 className="text-xs font-medium text-muted-foreground">
          Validation report
        </h6>
        <Badge variant={report.passed ? "secondary" : "destructive"}>
          {report.passed ? "Passed" : "Failed"}
        </Badge>
      </div>
      <p className="text-sm">{report.summary}</p>
      {report.criteria.length ? (
        <ul className="space-y-2">
          {report.criteria.map((item, index) => (
            <li
              key={`${index}-${item.criterion}`}
              className="rounded-md bg-muted/30 p-2"
            >
              <p className="flex items-start gap-2 text-sm">
                <span aria-label={item.passed ? "Passed" : "Failed"}>
                  {item.passed ? "✓" : "×"}
                </span>
                <span>{item.criterion}</span>
              </p>
              {item.evidence.length ? (
                <ul className="mt-1 space-y-1 pl-5 text-xs text-muted-foreground">
                  {item.evidence.map((evidence, evidenceIndex) => (
                    <li key={`${evidence.nodeId}-${evidenceIndex}`}>
                      <span>{evidence.nodeId}: </span>
                      <q>{evidence.quote}</q>
                    </li>
                  ))}
                </ul>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
