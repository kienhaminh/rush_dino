import { useEffect, useState } from "react";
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
  type WorkflowNode,
} from "../workflows/api";
import { MarkdownContent } from "../chat/MarkdownContent";
import { processKeys, processesApi } from "../processes/api";
import { workflowPath } from "../processes/workflow-definition";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type TaskDetail,
  type TaskPhase,
  type TaskWorkflowBatch,
} from "./api";
import { TaskEditor } from "./TaskEditor";
import { DoneWhen, PreparationPanel } from "./PreparationPanel";
import { coordinatorLine, isActiveTask } from "./taskState";
import { nodeTitle } from "../workflows/workflow-node-model";
import { RailPhase, StatusTag, RailStep } from "./TaskRail";
import { duration, railStatus, taskTag } from "./rail-status";
import { TaskPrototypes } from "../environments/PrototypeCard";
import { messageOf, readableError, request } from "../../lib/http";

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

function ExecutionInspection({
  taskId,
  executionId,
}: {
  taskId: string;
  executionId: string;
}) {
  const [open, setOpen] = useState(false);
  const detail = useQuery({
    queryKey: ["command-execution", taskId, executionId],
    queryFn: ({ signal }) =>
      request<unknown>(
        `/api/commands/v1/tasks/${encodeURIComponent(taskId)}/executions/${encodeURIComponent(executionId)}`,
        { signal },
      ),
    enabled: open,
  });
  return (
    <div className="min-w-0 basis-full">
      <Button
        variant="link"
        size="sm"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {open ? "Hide execution" : "Inspect execution"}
      </Button>
      {open ? (
        <div className="mt-2">
          {detail.isPending ? (
            <Spinner />
          ) : detail.isError ? (
            <p role="alert">{messageOf(detail.error)}</p>
          ) : (
            <TaskValue value={detail.data} />
          )}
        </div>
      ) : null}
    </div>
  );
}

export function TaskDetailPage() {
  const { id = "" } = useParams<{ id: string }>();
  return <TaskDetailView id={id} />;
}

/** One Task's header and rail; the Inbox List shows it beside the list. */
export function TaskDetailView({
  id,
  embedded = false,
}: {
  id: string;
  embedded?: boolean;
}) {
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

  const now = useNow(Boolean(detail && isActiveTask(detail.state)));
  const phaseLabel = detail ? taskTag(detail) : null;

  return (
    <section className="td" data-embedded={embedded} aria-label="Task details">
      {embedded ? null : (
        <div className="feature-page-header">
          <Link
            className="inline-flex h-8 items-center gap-1 rounded-lg border bg-background px-3 text-sm font-medium outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
            to="/inbox"
          >
            <ArrowLeft className="size-[16px]" aria-hidden="true" />
            Tasks
          </Link>
        </div>
      )}
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Task details content" }}
      >
        <div className="td-in">
          <div className="td-alerts">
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
                className="flex flex-wrap items-center gap-3 text-sm text-destructive"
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
              <div role="alert" className="text-sm text-destructive">
                {commandError}
              </div>
            ) : null}
            {projects.error ? (
              <div
                role="alert"
                className="flex flex-wrap items-center gap-3 text-sm text-destructive"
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
          </div>
          {detail && phaseLabel ? (
            <>
              <header className="td-h">
                <div className="td-meta">
                  <span className="td-project">
                    <span className="td-proj" aria-hidden="true">
                      {(projectName ?? "P").slice(0, 1).toUpperCase()}
                    </span>
                    {projectName ?? "Project"}
                  </span>
                  <StatusTag status={phaseLabel.status}>
                    {phaseLabel.label}
                  </StatusTag>
                  <time
                    className="td-time"
                    title={`Updated ${displayTime(detail.updatedAt)}`}
                  >
                    {duration(
                      detail.startedAt ?? detail.createdAt,
                      isActiveTask(detail.state)
                        ? now
                        : Date.parse(detail.updatedAt),
                    )}
                  </time>
                </div>
                <h1 title={detail.title}>{detail.title}</h1>
                <p className="td-request">
                  {preparing ? detail.preparation?.idea : detail.request}
                </p>
                <p className="td-line">
                  <CoordinatorLine detail={detail} />
                </p>
                {!preparing && detail.criteria.length ? (
                  <>
                    <div className="td-dwh">Done when</div>
                    <DoneWhen
                      criteria={detail.criteria}
                      checked={detail.state === "completed"}
                    />
                  </>
                ) : null}
                <div className="td-acts">
                  {detail.state === "draft" ? (
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={() => setEditing(true)}
                    >
                      Edit draft
                    </Button>
                  ) : null}
                  {canCancel ? (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={command.isPending}
                      onClick={() =>
                        command.mutate({ detail, action: "cancel" })
                      }
                    >
                      {command.isPending &&
                      command.variables?.action === "cancel" ? (
                        <Spinner data-icon="inline-start" />
                      ) : null}
                      {command.isPending &&
                      command.variables?.action === "cancel"
                        ? "Cancelling…"
                        : "Cancel"}
                    </Button>
                  ) : null}
                  {action ? (
                    <Button
                      size="sm"
                      variant="default"
                      disabled={command.isPending}
                      onClick={() => command.mutate({ detail, action })}
                    >
                      {command.isPending &&
                      command.variables?.action === action ? (
                        <Spinner data-icon="inline-start" />
                      ) : null}
                      {command.isPending && command.variables?.action === action
                        ? action === "start"
                          ? "Starting…"
                          : "Resuming…"
                        : actionLabel}
                    </Button>
                  ) : null}
                </div>
                {detail.result ? (
                  <section className="td-result" aria-label="Task result">
                    <h2>Result</h2>
                    <TaskValue value={parseOutput(detail.result)} />
                  </section>
                ) : null}
              </header>
              <TaskPrototypes taskId={detail.id} />
              <div className="td-rail" aria-label="Task progress">
                <PreparationPanel task={detail} now={now} />
                {detail.phases.map((phase, index) => (
                  <TaskPhaseEntry
                    key={phase.id}
                    phase={phase}
                    now={now}
                    latest={index === detail.phases.length - 1}
                  />
                ))}
                {!detail.phases.length && !detail.preparation ? (
                  <p className="td-empty">
                    {detail.state === "draft"
                      ? "Phase 1 starts when you start the task."
                      : "Phase 1 appears here when planning begins."}
                  </p>
                ) : null}
              </div>
              {detail.state === "needs_attention" && !preparing ? (
                <p className="td-empty">
                  Review any interrupted step in its execution audit and
                  reconcile its result before resuming.
                </p>
              ) : null}
              {editing && (!projects.data || !processes.data) ? (
                <div
                  role={projects.error || processes.error ? "alert" : "status"}
                  className="mt-4 flex flex-wrap items-center gap-3 text-sm"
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

function useNow(ticking: boolean) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!ticking) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [ticking]);
  return now;
}

/** The header tag: the phase that is running, or the Task's state once it settles. */
/** Who holds the Task, naming the saved Workflow it runs as a link. */
function CoordinatorLine({ detail }: { detail: TaskDetail }) {
  const line = coordinatorLine(detail);
  const name = detail.currentProcessName;
  const at = name && detail.currentProcessId ? line.indexOf(name) : -1;
  if (at < 0 || !name || !detail.currentProcessId) return line;
  return (
    <>
      {line.slice(0, at)}
      <Link
        className="rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
        to={workflowPath({ id: detail.currentProcessId })}
      >
        {name}
      </Link>
      {line.slice(at + name.length)}
    </>
  );
}

function stepCount(count: number) {
  return `${count} ${count === 1 ? "step" : "steps"}`;
}

function TaskPhaseEntry({
  phase,
  now,
  latest,
}: {
  phase: TaskPhase;
  now: number;
  latest: boolean;
}) {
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
  const process = phase.process;
  const adaptive = process?.mode === "adaptive";
  const status = planning ? "run" : railStatus(phase.state);
  const steps = process?.graph?.nodes.filter(
    (node) => !node.id.startsWith("__"),
  ).length;
  const title = process ? (
    process.mode === "fixed" ? (
      <Link
        className="rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
        to={workflowPath(process)}
      >
        {process.name}
      </Link>
    ) : (
      process.name
    )
  ) : planning ? (
    "Selecting Workflow"
  ) : (
    "No Workflow selected"
  );
  return (
    <RailPhase
      label={`Phase ${phase.ordinal + 1}`}
      status={status}
      title={title}
      kind={process?.mode ? (adaptive ? "Adaptive" : "Fixed") : undefined}
      tag={
        status === "done" ? null : (
          <StatusTag status={status}>
            {planning ? "Planning" : humanize(phase.state)}
          </StatusTag>
        )
      }
      time={duration(
        phase.createdAt,
        status === "run" || status === "wait"
          ? now
          : Date.parse(phase.updatedAt),
      )}
      meta={[
        `Phase ${phase.ordinal + 1}`,
        adaptive
          ? `${batches.length} ${batches.length === 1 ? "batch" : "batches"}`
          : steps
            ? stepCount(steps)
            : null,
        process ? `Version ${process.version}` : null,
      ]
        .filter(Boolean)
        .join(" · ")}
      note={phase.summary ?? process?.purpose}
      defaultOpen={latest || status === "run" || status === "wait"}
    >
      {batches.length ? (
        batches.map((batch, index) => (
          <TaskBatchSteps
            key={`${batch.ordinal}-${batch.workflowId}`}
            batch={batch}
            number={index + 1}
            showHeader={adaptive || batches.length > 1}
            now={now}
          />
        ))
      ) : (
        <p className="td-empty">
          {planning
            ? "The coordinator is choosing the Workflow for this phase."
            : "Steps appear here when the first batch is admitted."}
        </p>
      )}
    </RailPhase>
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

function TaskBatchSteps({
  batch,
  number,
  showHeader,
  now,
}: {
  batch: TaskWorkflowBatch;
  number: number;
  showHeader: boolean;
  now: number;
}) {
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
  const steps = (graph?.nodes ?? [])
    .filter((node) => !node.id.startsWith("__"))
    .map((node) => {
      const nodeAttempts = attempts
        .filter((attempt) => attempt.nodeId === node.id)
        .filter(
          (attempt) =>
            Boolean(batch.attempts) ||
            !workflow ||
            attempt.revisionId === workflow.revisionId,
        )
        .sort((left, right) => left.ordinal - right.ordinal);
      return { node, attempt: nodeAttempts.at(-1), tries: nodeAttempts.length };
    });
  const audit = `/workflows/${encodeURIComponent(batch.workflowId)}`;

  return (
    <ul className="td-run" aria-label={`Batch ${number}`}>
      {showHeader ? (
        <li className="td-runh">
          <span>
            {[
              `Batch ${number}`,
              batch.summary,
              batch.reason ? humanize(batch.reason) : null,
            ]
              .filter(Boolean)
              .join(" · ")}
          </span>
          <Link
            className="rounded-sm outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
            to={audit}
          >
            Execution audit <ExternalLink aria-hidden="true" />
          </Link>
        </li>
      ) : batch.reason ? (
        <li className="td-empty">{humanize(batch.reason)}</li>
      ) : null}
      {child.isPending && !batch.graph ? (
        <li className="td-empty" role="status">
          Loading steps…
        </li>
      ) : null}
      {child.error && !batch.graph ? (
        <li role="alert" className="td-empty">
          Steps could not be loaded.{" "}
          <Button variant="link" size="sm" onClick={() => void child.refetch()}>
            Retry
          </Button>
        </li>
      ) : null}
      {steps.map(({ node, attempt, tries }) => (
        <TaskStep
          key={node.id}
          node={node}
          attempt={attempt}
          tries={tries}
          now={now}
          audit={showHeader ? null : audit}
        />
      ))}
    </ul>
  );
}

function TaskStep({
  node,
  attempt,
  tries,
  now,
  audit,
}: {
  node: WorkflowNode;
  attempt?: WorkflowAttempt;
  tries: number;
  now: number;
  audit: string | null;
}) {
  const status = railStatus(attempt?.status ?? "queued");
  const output = parseOutput(attempt?.output);
  const kind =
    node.capability === "script" ? "Script" : humanize(node.capability);
  const note = [
    kind,
    tries > 1 ? `${tries} attempts` : null,
    attempt?.error ? "failed" : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <RailStep
      status={status}
      title={nodeTitle(node)}
      tag={
        status === "run" || status === "failed" || status === "wait" ? (
          <StatusTag status={status}>
            {humanize(attempt?.status ?? "")}
          </StatusTag>
        ) : null
      }
      time={
        attempt
          ? duration(
              attempt.startedAt,
              attempt.completedAt ? Date.parse(attempt.completedAt) : now,
            )
          : "–"
      }
      note={note}
      open={status === "failed" ? true : undefined}
    >
      {node.instructions ? (
        <p className="whitespace-pre-wrap text-muted-foreground">
          {node.instructions}
        </p>
      ) : null}
      <p className="text-xs text-muted-foreground">
        Inputs: {schemaFieldNames(node.inputSchema).join(", ") || "none"}
        {" · "}Outputs:{" "}
        {schemaFieldNames(node.outputSchema).join(", ") || "none"}
      </p>
      {attempt?.error ? (
        <div className="td-err">{readableError(attempt.error)}</div>
      ) : null}
      {output !== null ? (
        <section>
          <h3>Output</h3>
          <TaskValue value={output} />
        </section>
      ) : null}
      {node.validator?.criteria.length ? (
        <section>
          <h3>Step criteria</h3>
          <DoneWhen
            criteria={node.validator.criteria}
            checked={attempt?.nodeValidation?.passed}
          />
        </section>
      ) : null}
      {attempt?.nodeValidation ? (
        <NodeValidation report={attempt.nodeValidation} />
      ) : null}
      {attempt?.scriptExecutions?.length || attempt?.scriptExecutionId ? (
        <details>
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
                    state: attempt.status,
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
                  <ExecutionInspection
                    taskId={execution.commandTaskId}
                    executionId={execution.executionId}
                  />
                ) : null}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {audit ? (
        <Link
          className="inline-flex items-center gap-1 rounded-sm text-xs text-accent-foreground underline-offset-4 hover:underline outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
          to={audit}
        >
          Open execution audit{" "}
          <ExternalLink className="size-3" aria-hidden="true" />
        </Link>
      ) : null}
    </RailStep>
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
