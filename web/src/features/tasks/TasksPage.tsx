import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { PageHeading } from "@/components/PageHeading";
import { ContentLoading } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Alert, AlertDescription } from "@/components/ui/alert";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
  CardFooter,
} from "@/components/ui/card";
import {
  Empty,
  EmptyHeader,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@/components/ui/empty";
import {
  InputGroup,
  InputGroupInput,
  InputGroupAddon,
} from "@/components/ui/input-group";
import {
  Columns3Icon,
  SearchIcon,
  PlusIcon,
  ArrowUpRightIcon,
  CircleAlertIcon,
  GitBranchIcon,
  LayersIcon,
  RotateCwIcon,
} from "lucide-react";
import "./tasks.css";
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

const columns: { label: string; tone: string; states: TaskState[] }[] = [
  { label: "Draft", tone: "draft", states: ["draft"] },
  {
    label: "In progress",
    tone: "active",
    states: ["planning", "running", "cancelling"],
  },
  { label: "Needs attention", tone: "attention", states: ["needs_attention"] },
  { label: "Done", tone: "done", states: ["completed", "cancelled"] },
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
  if (state === "needs_attention") return "secondary";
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
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState<TaskState | "">("");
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

  const items = tasks.data?.items ?? [];
  const needle = search.trim().toLocaleLowerCase();
  const visibleTasks = items.filter(
    (task) =>
      (!status || task.state === status) &&
      (!needle ||
        [
          task.title,
          task.request,
          task.currentProcessName,
          projectNames.get(task.projectId),
        ]
          .filter(Boolean)
          .join(" ")
          .toLocaleLowerCase()
          .includes(needle)),
  );
  const filtered = Boolean(needle || status || projectId);
  const clearFilters = () => {
    setSearch("");
    setStatus("");
    setProjectId("");
  };
  const canCreate = assignmentsReady && !loadingError;

  return (
    <section className="tasks-page" aria-label="Tasks">
      <div className="tasks-heading">
        <PageHeading
          title={
            <span className="flex items-center gap-2">
              Tasks
              {tasks.data ? (
                <Badge variant="secondary">{items.length}</Badge>
              ) : null}
            </span>
          }
          subtitle="Manage work from request to completion."
        >
          <Button
            variant="outline"
            nativeButton={false}
            render={<Link to="/processes" />}
          >
            Phase guides
          </Button>
          <Button disabled={!canCreate} onClick={() => setEditing("new")}>
            <PlusIcon data-icon="inline-start" />
            New task
          </Button>
        </PageHeading>
      </div>
      <div className="tasks-toolbar">
        <span className="tasks-board-label">
          <Columns3Icon aria-hidden="true" /> Board
        </span>
        <InputGroup className="tasks-search">
          <InputGroupAddon>
            <SearchIcon aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            type="search"
            aria-label="Search tasks"
            placeholder="Search tasks…"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </InputGroup>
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
        <NativeSelect
          aria-label="Filter status"
          value={status}
          onChange={(event) => setStatus(event.target.value as TaskState | "")}
        >
          <option value="">All statuses</option>
          {columns
            .flatMap((column) => column.states)
            .map((state) => (
              <option key={state} value={state}>
                {stateLabel(state)}
              </option>
            ))}
        </NativeSelect>
        {filtered ? (
          <Button variant="ghost" size="sm" onClick={clearFilters}>
            Clear filters
          </Button>
        ) : null}
        <span className="tasks-visible-count" role="status" aria-live="polite">
          {tasks.data
            ? `${visibleTasks.length}${needle || status ? ` of ${items.length}` : ""} ${items.length === 1 ? "task" : "tasks"}`
            : "Loading…"}
        </span>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label="Refresh tasks"
          title="Refresh tasks"
          disabled={tasks.isFetching}
          onClick={retryAll}
        >
          {tasks.isFetching ? <Spinner /> : <RotateCwIcon />}
        </Button>
      </div>
      {loadingError || commandError ? (
        <Alert variant="destructive" className="tasks-notice">
          <CircleAlertIcon />
          <AlertDescription>
            {commandError ||
              "Unable to load tasks or their project and Workflow choices."}
          </AlertDescription>
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              setCommandError("");
              retryAll();
            }}
          >
            Retry
          </Button>
        </Alert>
      ) : null}
      {tasks.isPending || (!assignmentsReady && !loadingError) ? (
        <div className="tasks-loading" role="status">
          <ContentLoading label="Loading tasks…" />
        </div>
      ) : !tasks.error && visibleTasks.length === 0 ? (
        <Empty className="tasks-empty">
          <EmptyHeader>
            <EmptyTitle>
              {filtered ? "No matching tasks" : "No tasks yet"}
            </EmptyTitle>
            <EmptyDescription>
              {filtered
                ? "Try another search or clear your filters."
                : "Create a task to describe the outcome you need."}
            </EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            {filtered ? (
              <Button variant="outline" onClick={clearFilters}>
                Clear filters
              </Button>
            ) : (
              <Button
                variant="outline"
                disabled={!canCreate}
                onClick={() => setEditing("new")}
              >
                Create task
              </Button>
            )}
          </EmptyContent>
        </Empty>
      ) : (
        <ScrollArea
          horizontal
          className="task-board-scroll"
          viewportProps={{ tabIndex: 0, "aria-label": "Task board" }}
        >
          <div className="task-board">
            {columns.map((column) => {
              const columnTasks = visibleTasks.filter((task) =>
                column.states.includes(task.state),
              );
              return (
                <section
                  key={column.label}
                  aria-label={column.label}
                  className="task-column"
                  data-tone={column.tone}
                >
                  <div className="task-column-heading">
                    <span className="task-column-dot" aria-hidden="true" />
                    <h2>{column.label}</h2>
                    <Badge variant="secondary">{columnTasks.length}</Badge>
                  </div>
                  <div className="task-column-cards">
                    {columnTasks.map((task) => (
                      <TaskCard
                        key={task.id}
                        task={task}
                        projectName={
                          projectNames.get(task.projectId) ?? "Project"
                        }
                        busy={command.isPending}
                        pendingAction={
                          command.isPending &&
                          command.variables?.task.id === task.id
                            ? command.variables.action
                            : undefined
                        }
                        onCommand={(action) => command.mutate({ task, action })}
                        onEdit={() => setEditing(task)}
                      />
                    ))}
                    {!columnTasks.length ? (
                      <p className="task-column-empty">No tasks</p>
                    ) : null}
                  </div>
                  {column.tone === "draft" ? (
                    <Button
                      className="task-column-create"
                      variant="ghost"
                      size="sm"
                      disabled={!canCreate}
                      onClick={() => setEditing("new")}
                    >
                      <PlusIcon data-icon="inline-start" /> Create task
                    </Button>
                  ) : null}
                </section>
              );
            })}
          </div>
        </ScrollArea>
      )}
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
    <article
      className="task-card"
      aria-label={task.title}
      data-state={task.state}
    >
      <Card size="sm">
        <CardHeader>
          <div className="task-card-topline">
            <span className="task-card-project" title={projectName}>
              <span className="task-project-mark" aria-hidden="true">
                {Array.from(projectName.trim())[0]?.toUpperCase() || "#"}
              </span>
              <span className="truncate">{projectName}</span>
            </span>
            <Badge
              variant={stateVariant(task.state)}
              className="task-state-badge"
              data-state={task.state}
            >
              {stateLabel(task.state)}
            </Badge>
          </div>
          <CardTitle>
            <h3>
              <Link
                className="task-card-title"
                title={task.title}
                to={`/tasks/${encodeURIComponent(task.id)}`}
              >
                {task.title}
              </Link>
            </h3>
          </CardTitle>
          <CardDescription className="line-clamp-2">
            {task.request}
          </CardDescription>
        </CardHeader>
        <CardContent className="task-card-content">
          <div
            className="task-card-workflow"
            title={task.currentProcessName || undefined}
          >
            <GitBranchIcon aria-hidden="true" />
            <span className="truncate">
              {task.currentProcessName || "Workflow not selected"}
            </span>
          </div>
          {task.state === "needs_attention" && task.reason ? (
            <div
              className="task-card-reason"
              title={reasonText(task.reason) || undefined}
            >
              <CircleAlertIcon aria-hidden="true" />
              <p className="line-clamp-2">{reasonText(task.reason)}</p>
            </div>
          ) : null}
          {task.state === "completed" && task.result ? (
            <p className="task-card-result line-clamp-2" title={task.result}>
              {task.result}
            </p>
          ) : null}
          <div className="task-card-meta">
            <span>
              <LayersIcon aria-hidden="true" />
              {task.phaseCount} {task.phaseCount === 1 ? "phase" : "phases"}
            </span>
            <Button
              variant="ghost"
              size="xs"
              nativeButton={false}
              render={<Link to={`/tasks/${encodeURIComponent(task.id)}`} />}
            >
              View details <ArrowUpRightIcon data-icon="inline-end" />
            </Button>
          </div>
        </CardContent>
        {!["cancelling", "completed", "cancelled"].includes(task.state) ? (
          <CardFooter className="task-card-actions">
            {task.state === "draft" ? (
              <>
                <Button
                  size="xs"
                  variant="outline"
                  disabled={busy}
                  onClick={onEdit}
                >
                  Edit draft
                </Button>
                <Button
                  size="xs"
                  variant="outline"
                  disabled={busy}
                  onClick={() => onCommand("start")}
                >
                  {pendingAction === "start" ? "Starting…" : "Start"}
                </Button>
              </>
            ) : null}
            {task.state === "needs_attention" ? (
              <Button
                size="xs"
                variant="outline"
                disabled={busy}
                onClick={() => onCommand("resume")}
              >
                {pendingAction === "resume" ? "Resuming…" : "Resume"}
              </Button>
            ) : null}
            <Button
              size="xs"
              variant="ghost"
              disabled={busy}
              onClick={() => onCommand("cancel")}
            >
              {pendingAction === "cancel" ? "Cancelling…" : "Cancel task"}
            </Button>
          </CardFooter>
        ) : null}
      </Card>
    </article>
  );
}
