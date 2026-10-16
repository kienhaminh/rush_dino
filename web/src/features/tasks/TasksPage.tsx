import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { NativeSelect } from "@/components/ui/native-select";
import { Spinner } from "@/components/ui/spinner";
import { projectsApi, projectKeys } from "../projects/api";
import { processesApi, processKeys } from "../processes/api";
import { TaskEditor } from "./TaskEditor";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type TaskState,
  type TaskSummary,
} from "./api";

const columns: { label: string; states: TaskState[] }[] = [
  { label: "Draft", states: ["draft"] },
  { label: "In progress", states: ["planning", "running"] },
  { label: "Needs attention", states: ["needs_attention"] },
  { label: "Completed", states: ["completed"] },
  { label: "Cancelling", states: ["cancelling"] },
  { label: "Cancelled", states: ["cancelled"] },
];

function stateLabel(state: TaskState) {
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

function stateVariant(
  state: TaskState,
): "default" | "secondary" | "outline" | "destructive" {
  if (state === "completed") return "secondary";
  if (state === "needs_attention") return "destructive";
  if (state === "planning" || state === "running") return "default";
  return "outline";
}

function reasonText(value: string | null) {
  if (!value) return null;
  return value.replaceAll("_", " ");
}

export function TasksPage() {
  const client = useQueryClient();
  const [projectId, setProjectId] = useState("");
  const [editing, setEditing] = useState<TaskSummary | "new" | null>(null);
  const [commandError, setCommandError] = useState("");
  const queryKey = taskKeys.list(projectId);
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
  });
  const tasks = useQuery({
    queryKey,
    queryFn: ({ signal }) => tasksApi.list(projectId, signal),
    refetchInterval: (query) =>
      query.state.data?.items.some((task) =>
        ["planning", "running", "cancelling"].includes(task.state),
      )
        ? 2000
        : false,
  });
  const command = useMutation({
    mutationFn: ({
      task,
      action,
    }: {
      task: TaskSummary;
      action: "start" | "cancel" | "resume";
    }) =>
      tasksApi.command(task.id, {
        action,
        commandId: newTaskCommandId(),
        expectedVersion: task.version,
      }),
    onMutate: () => {
      setCommandError("");
    },
    onError: (error) => {
      setCommandError(
        error instanceof Error ? error.message : "Unable to update this task.",
      );
    },
    onSuccess: (detail) => {
      client.setQueryData(taskKeys.detail(detail.id), detail);
    },
    onSettled: async (_data, _error, variables) => {
      await Promise.all([
        client.invalidateQueries({ queryKey }),
        client.invalidateQueries({
          queryKey: taskKeys.detail(variables.task.id),
        }),
      ]);
    },
  });

  const projectNames = useMemo(
    () =>
      new Map(
        (projects.data?.items ?? []).map((project) => [
          project.id,
          project.name,
        ]),
      ),
    [projects.data],
  );
  const assignmentsReady = Boolean(projects.data && processes.data);
  const loadingError = tasks.error || projects.error || processes.error;
  const retryAll = () => {
    void tasks.refetch();
    void projects.refetch();
    void processes.refetch();
  };

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label="Tasks"
    >
      <div className="flex shrink-0 flex-wrap items-center gap-3 border-b p-4">
        <div className="mr-auto min-w-0">
          <h1 className="text-lg font-semibold">Tasks</h1>
          <p className="text-sm text-muted-foreground">
            Describe a request; the agent plans and verifies the work.
          </p>
        </div>
        <NativeSelect
          aria-label="Filter Project"
          value={projectId}
          onChange={(event) => setProjectId(event.target.value)}
        >
          <option value="">All projects</option>
          {projects.data?.items.map((project) => (
            <option key={project.id} value={project.id}>
              {project.name}
            </option>
          ))}
        </NativeSelect>
        <Button
          disabled={!assignmentsReady || Boolean(loadingError)}
          onClick={() => setEditing("new")}
        >
          New task
        </Button>
      </div>
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Task board" }}
      >
        <div className="space-y-4 p-4">
          {!loadingError && (!projects.data || !processes.data) ? (
            <p
              role="status"
              className="flex items-center gap-2 text-sm text-muted-foreground"
            >
              <Spinner /> Loading project and Workflow choices…
            </p>
          ) : null}
          {loadingError ? (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm"
            >
              <span>
                Unable to load tasks or their project and Workflow choices.
              </span>
              <Button variant="outline" size="sm" onClick={retryAll}>
                Retry
              </Button>
            </div>
          ) : null}
          {commandError ? (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/40 bg-destructive/5 p-3 text-sm"
            >
              <span>{commandError}</span>
              <Button
                variant="outline"
                size="sm"
                onClick={() => {
                  setCommandError("");
                  void tasks.refetch();
                }}
              >
                Refresh tasks
              </Button>
            </div>
          ) : null}
          {tasks.isPending ? (
            <div
              className="flex items-center gap-2 py-6 text-sm text-muted-foreground"
              role="status"
            >
              <Spinner /> Loading tasks…
            </div>
          ) : null}
          {!tasks.isPending &&
          !tasks.error &&
          tasks.data?.items.length === 0 ? (
            <div className="rounded-xl border border-dashed p-6 text-center">
              <h2 className="font-medium">No tasks yet</h2>
              <p className="mt-1 text-sm text-muted-foreground">
                Create a task to describe the outcome you need.
              </p>
            </div>
          ) : null}
          <div className="grid min-w-0 grid-cols-1 items-start gap-4 md:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-6">
            {columns.map((column) => {
              const items =
                tasks.data?.items.filter((task) =>
                  column.states.includes(task.state),
                ) ?? [];
              return (
                <section
                  key={column.label}
                  aria-label={column.label}
                  className="min-w-0 space-y-3 rounded-xl bg-muted/40 p-3 xl:min-h-56"
                >
                  <h2 className="font-semibold">
                    {column.label}{" "}
                    <span className="text-muted-foreground">
                      {items.length}
                    </span>
                  </h2>
                  {items.map((task) => (
                    <TaskCard
                      key={task.id}
                      task={task}
                      projectName={
                        projectNames.get(task.projectId) ?? "Project"
                      }
                      busy={command.isPending}
                      pendingAction={
                        command.variables?.task.id === task.id
                          ? command.variables.action
                          : undefined
                      }
                      onCommand={(action) => command.mutate({ task, action })}
                      onEdit={() => setEditing(task)}
                    />
                  ))}
                </section>
              );
            })}
          </div>
        </div>
      </ScrollArea>
      {editing ? (
        <TaskEditor
          detail={editing === "new" ? undefined : editing}
          projects={projects.data?.items ?? []}
          processes={processes.data?.items ?? []}
          onClose={() => setEditing(null)}
          onSaved={async () => {
            setEditing(null);
            await Promise.all([
              client.invalidateQueries({ queryKey: taskKeys.all }),
              client.invalidateQueries({ queryKey: projectKeys.all }),
            ]);
          }}
        />
      ) : null}
    </section>
  );
}

function TaskCard({
  task,
  projectName,
  busy,
  pendingAction,
  onCommand,
  onEdit,
}: {
  task: TaskSummary;
  projectName: string;
  busy: boolean;
  pendingAction?: "start" | "cancel" | "resume";
  onCommand: (action: "start" | "cancel" | "resume") => void;
  onEdit: () => void;
}) {
  return (
    <article className="min-w-0 space-y-3 rounded-lg border bg-card p-3 text-sm [overflow-wrap:anywhere]">
      <div className="flex items-start justify-between gap-2">
        <h3 className="line-clamp-3 min-w-0 font-semibold whitespace-pre-wrap">
          <Link
            className="rounded-sm outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
            to={`/tasks/${encodeURIComponent(task.id)}`}
          >
            {task.title}
          </Link>
        </h3>
        <Badge variant={stateVariant(task.state)}>
          {stateLabel(task.state)}
        </Badge>
      </div>
      <p className="line-clamp-3 text-muted-foreground">{task.request}</p>
      <div className="space-y-1 text-xs text-muted-foreground">
        <p>{projectName}</p>
        {task.currentProcessName ? (
          <p>Current Workflow · {task.currentProcessName}</p>
        ) : null}
        <p>
          {task.phaseCount} {task.phaseCount === 1 ? "phase" : "phases"}
        </p>
      </div>
      {task.state === "needs_attention" && task.reason ? (
        <p className="text-xs text-destructive">{reasonText(task.reason)}</p>
      ) : null}
      {task.state === "completed" && task.result ? (
        <p className="line-clamp-3 rounded-md bg-muted/50 p-2 text-xs">
          {task.result}
        </p>
      ) : null}
      <div className="flex flex-wrap gap-2">
        {task.state === "draft" ? (
          <>
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={onEdit}
            >
              Edit draft
            </Button>
            <Button
              size="sm"
              disabled={busy}
              onClick={() => onCommand("start")}
            >
              {pendingAction === "start" ? "Starting…" : "Start"}
            </Button>
          </>
        ) : null}
        {task.state === "needs_attention" ? (
          <Button size="sm" disabled={busy} onClick={() => onCommand("resume")}>
            {pendingAction === "resume" ? "Resuming…" : "Resume"}
          </Button>
        ) : null}
        {!["cancelling", "completed", "cancelled"].includes(task.state) ? (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => onCommand("cancel")}
          >
            {pendingAction === "cancel" ? "Cancelling…" : "Cancel task"}
          </Button>
        ) : null}
        <Link
          className="inline-flex h-8 items-center rounded-lg px-2 text-xs font-medium text-primary underline-offset-4 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          to={`/tasks/${encodeURIComponent(task.id)}`}
        >
          View details
        </Link>
      </div>
    </article>
  );
}
