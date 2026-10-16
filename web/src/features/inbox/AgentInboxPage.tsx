import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import {
  ArrowUpRightIcon,
  CircleAlertIcon,
  CircleCheckIcon,
  CircleSlashIcon,
  LayersIcon,
  PencilLineIcon,
  PlusIcon,
  RotateCwIcon,
  SearchIcon,
  SparkleIcon,
  TriangleAlertIcon,
} from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import { NativeSelect } from "@/components/ui/native-select";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { processesApi, processKeys } from "../processes/api";
import { projectKeys, projectsApi } from "../projects/api";
import { TaskEditor } from "../tasks/TaskEditor";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type TaskPhase,
  type TaskState,
  type TaskSummary,
} from "../tasks/api";
import { isActiveTask, reasonText, stateLabel } from "../tasks/taskState";
import "./inbox.css";

type GroupKey = "attention" | "active" | "draft" | "done";
type Filter = GroupKey | "all";
type Action = "start" | "cancel" | "resume";

const groups: { key: GroupKey; label: string; states: TaskState[] }[] = [
  { key: "attention", label: "Needs you", states: ["needs_attention"] },
  {
    key: "active",
    label: "Running",
    states: ["planning", "running", "cancelling"],
  },
  { key: "draft", label: "Drafts", states: ["draft"] },
  { key: "done", label: "Done", states: ["completed", "cancelled"] },
];

function groupOf(state: TaskState): GroupKey {
  return groups.find((group) => group.states.includes(state))!.key;
}

function elapsed(from: string, now: number) {
  const seconds = Math.max(0, Math.floor((now - Date.parse(from)) / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60)
    return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ${String(minutes % 60).padStart(2, "0")}m`;
  return `${Math.floor(hours / 24)}d`;
}

function ago(from: string, now: number) {
  const seconds = Math.max(0, Math.floor((now - Date.parse(from)) / 1000));
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ago`;
  return `${Math.floor(seconds / 86400)}d ago`;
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

export function AgentInboxPage() {
  const client = useQueryClient();
  const [projectId, setProjectId] = useState("");
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [openId, setOpenId] = useState<string | null>(null);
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
      query.state.data?.items.some((task) => isActiveTask(task.state))
        ? 2000
        : false,
  });
  const command = useMutation({
    mutationFn: ({ task, action }: { task: TaskSummary; action: Action }) =>
      tasksApi.command(task.id, {
        action,
        commandId: newTaskCommandId(),
        expectedVersion: task.version,
      }),
    onMutate: () => setCommandError(""),
    onError: (error) =>
      setCommandError(
        error instanceof Error ? error.message : "Unable to update this task.",
      ),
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
  const items = useMemo(() => tasks.data?.items ?? [], [tasks.data]);
  const now = useNow(items.some((task) => isActiveTask(task.state)));
  const needle = search.trim().toLocaleLowerCase();
  const matching = items.filter(
    (task) =>
      !needle ||
      [
        task.title,
        task.request,
        task.currentProcessName,
        projectNames.get(task.projectId),
      ]
        .filter(Boolean)
        .join(" ")
        .toLocaleLowerCase()
        .includes(needle),
  );
  const counts = Object.fromEntries(
    groups.map((group) => [
      group.key,
      matching.filter((task) => group.states.includes(task.state)).length,
    ]),
  ) as Record<GroupKey, number>;
  const visibleGroups = groups
    .filter((group) => filter === "all" || filter === group.key)
    .map((group) => ({
      ...group,
      tasks: matching
        .filter((task) => group.states.includes(task.state))
        .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt)),
    }))
    .filter((group) => group.tasks.length);
  const visibleCount = visibleGroups.reduce(
    (total, group) => total + group.tasks.length,
    0,
  );

  const assignmentsReady = Boolean(projects.data && processes.data);
  const loadingError = tasks.error || projects.error || processes.error;
  const canCreate = assignmentsReady && !loadingError;
  const filtered = Boolean(needle || projectId || filter !== "all");
  const retryAll = () => {
    void tasks.refetch();
    void projects.refetch();
    void processes.refetch();
  };
  const clearFilters = () => {
    setSearch("");
    setProjectId("");
    setFilter("all");
  };

  return (
    <section className="inbox-page" aria-label="Agent inbox">
      <div className="inbox-heading">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h1>Agent inbox</h1>
            {counts.attention ? (
              <Badge variant="destructive">{counts.attention} need you</Badge>
            ) : null}
          </div>
          <p>Every background task in one calm list.</p>
        </div>
        <div className="inbox-heading-actions">
          <Button
            variant="outline"
            nativeButton={false}
            render={<Link to="/processes" />}
          >
            Phase guides
          </Button>
          <Button disabled={!canCreate} onClick={() => setEditing("new")}>
            <PlusIcon data-icon="inline-start" /> New task
          </Button>
        </div>
      </div>
      <div className="inbox-toolbar">
        <Tabs
          value={filter}
          onValueChange={(value) => setFilter(value as Filter)}
        >
          <TabsList aria-label="Filter inbox">
            <TabsTrigger value="all">
              All <span className="inbox-tab-count">{matching.length}</span>
            </TabsTrigger>
            {groups.map((group) => (
              <TabsTrigger key={group.key} value={group.key}>
                {group.label}
                <span className="inbox-tab-count">{counts[group.key]}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <InputGroup className="inbox-search">
          <InputGroupAddon>
            <SearchIcon aria-hidden="true" />
          </InputGroupAddon>
          <InputGroupInput
            type="search"
            aria-label="Search inbox"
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
        <Button
          className="ml-auto"
          variant="ghost"
          size="icon-sm"
          aria-label="Refresh inbox"
          title="Refresh inbox"
          disabled={tasks.isFetching}
          onClick={retryAll}
        >
          {tasks.isFetching ? <Spinner /> : <RotateCwIcon />}
        </Button>
      </div>
      {loadingError || commandError ? (
        <Alert variant="destructive" className="inbox-notice">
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
        <div className="inbox-loading" role="status">
          <Spinner /> Loading inbox…
        </div>
      ) : !tasks.error && visibleCount === 0 ? (
        <Empty className="inbox-empty">
          <EmptyHeader>
            <EmptyTitle>
              {filtered ? "Nothing here" : "Your inbox is empty"}
            </EmptyTitle>
            <EmptyDescription>
              {filtered
                ? "Try another tab, search or project."
                : "Create a task and agents will report back here."}
            </EmptyDescription>
          </EmptyHeader>
          <EmptyContent>
            {filtered ? (
              <Button variant="outline" onClick={clearFilters}>
                Clear filters
              </Button>
            ) : (
              <Button disabled={!canCreate} onClick={() => setEditing("new")}>
                Create task
              </Button>
            )}
          </EmptyContent>
        </Empty>
      ) : (
        <ScrollArea
          className="inbox-scroll"
          viewportProps={{ tabIndex: 0, "aria-label": "Agent inbox tasks" }}
        >
          <div className="inbox-list">
            {visibleGroups.map((group) => (
              <section
                key={group.key}
                className="inbox-group"
                data-tone={group.key}
                aria-label={group.label}
              >
                <h2 className="inbox-group-heading">
                  <SparkleIcon aria-hidden="true" />
                  {group.label}
                  <span className="inbox-group-count">
                    {group.tasks.length}
                  </span>
                </h2>
                {group.tasks.map((task) => (
                  <InboxRow
                    key={task.id}
                    task={task}
                    now={now}
                    projectName={projectNames.get(task.projectId) ?? "Project"}
                    open={openId === task.id}
                    onToggle={() =>
                      setOpenId((id) => (id === task.id ? null : task.id))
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
              </section>
            ))}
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

function StatusIcon({ state }: { state: TaskState }) {
  if (isActiveTask(state)) return <Spinner />;
  if (state === "needs_attention") return <TriangleAlertIcon />;
  if (state === "completed") return <CircleCheckIcon />;
  if (state === "cancelled") return <CircleSlashIcon />;
  return <PencilLineIcon />;
}

function statusText(task: TaskSummary, now: number) {
  if (isActiveTask(task.state))
    return `${stateLabel(task.state)} · updated ${elapsed(task.updatedAt, now)} ago`;
  if (task.state === "needs_attention")
    return `Waiting for you · ${ago(task.updatedAt, now)}`;
  return `${stateLabel(task.state)} · ${ago(task.updatedAt, now)}`;
}

function InboxRow({
  task,
  now,
  projectName,
  open,
  onToggle,
  busy,
  pendingAction,
  onCommand,
  onEdit,
}: {
  task: TaskSummary;
  now: number;
  projectName: string;
  open: boolean;
  onToggle: () => void;
  busy: boolean;
  pendingAction?: Action;
  onCommand: (action: Action) => void;
  onEdit: () => void;
}) {
  const detailId = `inbox-row-${task.id}`;
  const tone = groupOf(task.state);
  const summary =
    task.state === "needs_attention"
      ? reasonText(task.reason) || task.request
      : task.state === "completed" && task.result
        ? task.result
        : task.request;
  return (
    <article
      className="inbox-row"
      data-tone={tone}
      data-state={task.state}
      data-open={open || undefined}
      aria-label={task.title}
    >
      <button
        type="button"
        className="inbox-row-trigger"
        aria-expanded={open}
        aria-controls={detailId}
        onClick={onToggle}
      >
        <SparkleIcon className="inbox-row-mark" aria-hidden="true" />
        <span className="inbox-row-body">
          <span className="inbox-row-title">{task.title}</span>
          <span className="inbox-row-summary">{summary}</span>
          <span className="inbox-row-status">
            <span className="inbox-row-state">
              <StatusIcon state={task.state} />
              {statusText(task, now)}
            </span>
            <span className="inbox-row-meta">
              <span className="truncate" title={projectName}>
                {projectName}
              </span>
              <span className="inbox-row-phases">
                <LayersIcon aria-hidden="true" />
                {task.phaseCount}
              </span>
            </span>
          </span>
        </span>
      </button>
      {open ? (
        <InboxRowDetail
          id={detailId}
          task={task}
          now={now}
          busy={busy}
          pendingAction={pendingAction}
          onCommand={onCommand}
          onEdit={onEdit}
        />
      ) : null}
    </article>
  );
}

function phaseLabel(phase: TaskPhase) {
  return phase.process?.name || `Phase ${phase.ordinal}`;
}

function InboxRowDetail({
  id,
  task,
  now,
  busy,
  pendingAction,
  onCommand,
  onEdit,
}: {
  id: string;
  task: TaskSummary;
  now: number;
  busy: boolean;
  pendingAction?: Action;
  onCommand: (action: Action) => void;
  onEdit: () => void;
}) {
  const detail = useQuery({
    queryKey: taskKeys.detail(task.id),
    queryFn: ({ signal }) => tasksApi.get(task.id, signal),
    refetchInterval: isActiveTask(task.state) ? 2000 : false,
  });
  const phases = [...(detail.data?.phases ?? [])]
    .sort((a, b) => a.ordinal - b.ordinal)
    .slice(-4);
  const canCancel = !["cancelling", "completed", "cancelled"].includes(
    task.state,
  );
  return (
    <div className="inbox-row-detail" id={id}>
      <p className="inbox-row-workflow">
        {task.currentProcessName || "Workflow not selected"}
      </p>
      {detail.isPending ? (
        <p className="inbox-row-note" role="status">
          <Spinner /> Loading steps…
        </p>
      ) : detail.isError ? (
        <p className="inbox-row-note">
          Unable to load steps.{" "}
          <Button variant="link" size="xs" onClick={() => detail.refetch()}>
            Retry
          </Button>
        </p>
      ) : phases.length ? (
        <ol className="inbox-steps">
          {phases.map((phase) => (
            <li key={phase.id} data-state={phase.state}>
              <span className="inbox-step-dot" aria-hidden="true" />
              <span className="inbox-step-text">
                <span>
                  {phaseLabel(phase)} · {phase.state.replaceAll("_", " ")}
                </span>
                {phase.summary ? (
                  <span className="inbox-step-summary">{phase.summary}</span>
                ) : null}
              </span>
              <time dateTime={phase.updatedAt}>
                {ago(phase.updatedAt, now)}
              </time>
            </li>
          ))}
        </ol>
      ) : (
        <p className="inbox-row-note">No steps yet.</p>
      )}
      <div className="inbox-row-actions">
        {canCancel ? (
          <Button
            size="xs"
            variant="ghost"
            disabled={busy}
            onClick={() => onCommand("cancel")}
          >
            {pendingAction === "cancel" ? "Cancelling…" : "Cancel"}
          </Button>
        ) : null}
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
              disabled={busy}
              onClick={() => onCommand("start")}
            >
              {pendingAction === "start" ? "Starting…" : "Start"}
            </Button>
          </>
        ) : null}
        {task.state === "needs_attention" ? (
          <Button size="xs" disabled={busy} onClick={() => onCommand("resume")}>
            {pendingAction === "resume" ? "Resuming…" : "Resume"}
          </Button>
        ) : null}
        <Button
          size="xs"
          variant="outline"
          nativeButton={false}
          render={<Link to={`/tasks/${encodeURIComponent(task.id)}`} />}
        >
          Open <ArrowUpRightIcon data-icon="inline-end" />
        </Button>
      </div>
    </div>
  );
}
