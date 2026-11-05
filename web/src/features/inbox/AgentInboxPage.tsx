import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import {
  CircleAlertIcon,
  CircleIcon,
  Layers2Icon,
  ListFilterIcon,
  LoaderCircleIcon,
  CircleCheck,
  PlusIcon,
  RotateCwIcon,
  SearchIcon,
  SparklesIcon,
  TriangleIcon,
} from "lucide-react";
import { duration, taskStrip, taskTag } from "../tasks/rail-status";
import { TaskDetailView } from "../tasks/TaskDetailPage";
import { BoardListSwitch, type BoardListView } from "../../app/BoardListSwitch";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button, buttonVariants } from "@/components/ui/button";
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
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import { processesApi, processKeys } from "../processes/api";
import { projectKeys, projectsApi } from "../projects/api";
import { TaskEditor } from "../tasks/TaskEditor";
import {
  newTaskCommandId,
  taskKeys,
  tasksApi,
  type TaskDetail,
  type TaskPhase,
  type TaskState,
  type TaskSummary,
} from "../tasks/api";
import {
  coordinatorLine,
  howItRuns,
  isActiveTask,
  reasonText,
  stateLabel,
} from "../tasks/taskState";
import "./inbox.css";

type LaneKey = "needs" | "running" | "done";
type View = BoardListView;
type Action = "start" | "cancel" | "resume";
type Status = "waiting" | "draft" | "running" | "done" | "cancelled";

const lanes: { key: LaneKey; label: string; states: TaskState[] }[] = [
  { key: "needs", label: "Needs you", states: ["needs_attention", "draft"] },
  {
    key: "running",
    label: "Running",
    states: ["planning", "running", "cancelling"],
  },
  { key: "done", label: "Done", states: ["completed", "cancelled"] },
];
const VIEW_KEY = "rushdino.inbox.view";

function statusOf(state: TaskState): Status {
  if (state === "needs_attention") return "waiting";
  if (state === "draft") return "draft";
  if (state === "completed") return "done";
  if (state === "cancelled") return "cancelled";
  return "running";
}

function ago(from: string, now: number) {
  const seconds = Math.max(0, Math.floor((now - Date.parse(from)) / 1000));
  if (seconds < 30) return "now";
  if (seconds < 3600) return `${Math.max(1, Math.floor(seconds / 60))}m ago`;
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

function readView(): View {
  try {
    return localStorage.getItem(VIEW_KEY) === "list" ? "list" : "board";
  } catch {
    return "board";
  }
}

/** Glides cards to their new lane or position after a re-render. */
function useGlide(root: React.RefObject<HTMLElement | null>, key: string) {
  const rects = useRef(new Map<string, DOMRect>());
  useLayoutEffect(() => {
    const node = root.current;
    if (!node) return;
    const reduce = window.matchMedia(
      "(prefers-reduced-motion: reduce)",
    ).matches;
    const next = new Map<string, DOMRect>();
    node.querySelectorAll<HTMLElement>("[data-id]").forEach((card) => {
      const rect = card.getBoundingClientRect();
      next.set(card.dataset.id!, rect);
      const prev = rects.current.get(card.dataset.id!);
      if (!prev || reduce) return;
      const dx = prev.left - rect.left;
      const dy = prev.top - rect.top;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
      card.animate(
        [
          { transform: `translate(${dx}px, ${dy}px)` },
          { transform: "translate(0, 0)" },
        ],
        { duration: 460, easing: "cubic-bezier(0.32, 0.72, 0.24, 1)" },
      );
    });
    rects.current = next;
  }, [root, key]);
}

export function AgentInboxPage() {
  const client = useQueryClient();
  const [searchParams, setSearchParams] = useSearchParams();
  const navigate = useNavigate();
  const [projectId, setProjectId] = useState("");
  const [search, setSearch] = useState("");
  const [view, setView] = useState<View>(readView);
  const [openId, setOpenId] = useState<string | null>(null);
  const [editing, setEditing] = useState<TaskSummary | "new" | null>(null);
  const [commandError, setCommandError] = useState("");
  const [notice, setNotice] = useState<{
    task: TaskDetail;
    started: boolean;
  } | null>(null);
  const clearNotice = useCallback(() => setNotice(null), []);
  const lanesRef = useRef<HTMLDivElement>(null);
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
      setNotice(null);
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
  const now = useNow(
    items.some(
      (task) => isActiveTask(task.state) || task.state === "needs_attention",
    ),
  );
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
  const laneTasks = lanes.map((lane) => ({
    ...lane,
    tasks: matching
      .filter((task) => lane.states.includes(task.state))
      .sort(
        (a, b) =>
          lane.states.indexOf(a.state) - lane.states.indexOf(b.state) ||
          Date.parse(b.updatedAt) - Date.parse(a.updatedAt),
      ),
  }));
  const layoutKey = laneTasks
    .map((lane) => lane.tasks.map((task) => task.id).join(","))
    .join("|");
  useGlide(lanesRef, `${view}|${layoutKey}`);

  const assignmentsReady = Boolean(projects.data && processes.data);
  const loadingError = tasks.error || projects.error || processes.error;
  const canCreate = assignmentsReady && !loadingError;
  const requestedWorkflowId = searchParams.get("workflow");
  const creatingFromWorkflow = Boolean(
    requestedWorkflowId && canCreate && !editing,
  );
  const closeEditor = () => {
    setEditing(null);
    if (requestedWorkflowId) {
      const next = new URLSearchParams(searchParams);
      next.delete("workflow");
      setSearchParams(next, { replace: true });
    }
  };
  const filtered = Boolean(needle || projectId);
  const needCount = matching.filter(
    (task) => task.state === "needs_attention",
  ).length;
  const runningCount = matching.filter((task) =>
    isActiveTask(task.state),
  ).length;
  const chooseView = (next: View) => {
    setView(next);
    try {
      localStorage.setItem(VIEW_KEY, next);
    } catch {
      // Storage can be unavailable; the choice still applies to this page.
    }
  };
  const requestedTaskId = searchParams.get("task");
  const ordered = laneTasks.flatMap((lane) => lane.tasks);
  const selectedId =
    ordered.find((task) => task.id === requestedTaskId)?.id ??
    ordered[0]?.id ??
    null;
  const selectTask = (id: string) => {
    // Phones show the list alone, so a row opens the Task page.
    if (window.matchMedia("(max-width: 767px)").matches) {
      navigate(`/tasks/${encodeURIComponent(id)}`);
      return;
    }
    const next = new URLSearchParams(searchParams);
    next.set("task", id);
    setSearchParams(next, { replace: true });
  };
  const projectOptions = [
    { value: "", label: "All projects" },
    ...(projects.data?.items ?? []).map((p) => ({
      value: p.id,
      label: p.name,
    })),
  ];
  const retryAll = () => {
    void tasks.refetch();
    void projects.refetch();
    void processes.refetch();
  };
  const clearFilters = () => {
    setSearch("");
    setProjectId("");
  };

  return (
    <section className="inbox-page" aria-label="Tasks">
      <div className="aic" data-view={view}>
        <BoardListSwitch value={view} onChange={chooseView} />
        {view === "board" ? (
          <div className="aic__tools">
            <InputGroup className="w-50 max-md:w-auto max-md:flex-1">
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
            <Select
              items={[
                { value: "", label: "All projects" },
                ...(projects.data?.items ?? []).map((p) => ({
                  value: p.id,
                  label: p.name,
                })),
              ]}
              value={projectId}
              onValueChange={(value) => setProjectId(value ?? "")}
            >
              <SelectTrigger
                size="sm"
                aria-label="Filter Project"
                className="max-w-[180px]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {[
                    { value: "", label: "All projects" },
                    ...(projects.data?.items ?? []).map((p) => ({
                      value: p.id,
                      label: p.name,
                    })),
                  ].map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label="Refresh inbox"
              title="Refresh inbox"
              disabled={tasks.isFetching}
              onClick={retryAll}
            >
              {tasks.isFetching ? <Spinner /> : <RotateCwIcon />}
            </Button>
            <span className="aic__tools-end">
              <Button
                variant="outline"
                nativeButton={false}
                render={<Link to="/workflows" />}
              >
                Workflows
              </Button>
              <Button disabled={!canCreate} onClick={() => setEditing("new")}>
                <PlusIcon data-icon="inline-start" /> New task
              </Button>
            </span>
          </div>
        ) : null}
        {loadingError || commandError ? (
          <Alert
            appearance="inline"
            variant="destructive"
            className="mx-6 mb-3 w-auto shrink-0"
          >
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
          <div className="aic__loading" role="status">
            <Spinner /> Loading inbox…
          </div>
        ) : view === "list" ? (
          <div className="aic-md">
            <nav className="aic-ls" aria-label="Tasks">
              <div className="aic-ls-tools" role="search">
                <InputGroup className="h-[28px] min-w-0 flex-1">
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
                <Select
                  items={projectOptions}
                  value={projectId}
                  onValueChange={(value) => setProjectId(value ?? "")}
                >
                  <SelectTrigger
                    variant="icon"
                    aria-label="Filter Project"
                    title={`Filter by project · ${projectOptions.find((option) => option.value === projectId)?.label ?? "All projects"}`}
                    data-active={Boolean(projectId) || undefined}
                  >
                    <ListFilterIcon aria-hidden="true" />
                  </SelectTrigger>
                  <SelectContent align="end" alignItemWithTrigger={false}>
                    <SelectGroup>
                      {projectOptions.map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {option.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label="New task"
                  title="New task"
                  disabled={!canCreate}
                  onClick={() => setEditing("new")}
                >
                  <PlusIcon />
                </Button>
              </div>
              {matching.length === 0 && !tasks.error ? (
                <div className="aic-ls-empty">
                  <p>
                    {filtered ? "No matching tasks" : "Your inbox is empty"}
                  </p>
                  {filtered ? (
                    <Button variant="outline" size="sm" onClick={clearFilters}>
                      Clear filters
                    </Button>
                  ) : null}
                </div>
              ) : null}
              {laneTasks.map((lane) =>
                lane.tasks.length ? (
                  <section key={lane.key} aria-label={lane.label}>
                    <h2>
                      {lane.label}
                      <em>{lane.tasks.length}</em>
                    </h2>
                    <ul>
                      {lane.tasks.map((task) => (
                        <li key={task.id}>
                          <TaskRow
                            task={task}
                            now={now}
                            current={task.id === selectedId}
                            onSelect={() => selectTask(task.id)}
                          />
                        </li>
                      ))}
                    </ul>
                  </section>
                ) : null,
              )}
            </nav>
            <div className="aic-dt">
              {selectedId ? (
                <TaskDetailView key={selectedId} id={selectedId} embedded />
              ) : null}
            </div>
          </div>
        ) : !tasks.error && matching.length === 0 ? (
          <Empty className="min-h-0">
            <EmptyHeader>
              <EmptyTitle>
                {filtered ? "No matching tasks" : "Your inbox is empty"}
              </EmptyTitle>
              <EmptyDescription>
                {filtered
                  ? "Try another search or project."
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
            className="min-h-0 min-w-0 flex-1"
            viewportProps={{
              tabIndex: 0,
              "aria-label": "Tasks",
              className: "overscroll-contain",
            }}
          >
            <div className="aic__lanes" ref={lanesRef}>
              {laneTasks.map((lane) => (
                <section
                  key={lane.key}
                  className="aic__lane"
                  aria-label={lane.label}
                >
                  <header className="aic__lane-head">
                    <span className="aic__lane-spark" aria-hidden="true">
                      <SparkIcon />
                    </span>
                    <h2 className="aic__lane-name">{lane.label}</h2>
                    <span className="aic__count">{lane.tasks.length}</span>
                  </header>
                  {lane.tasks.length ? (
                    <ul className="aic__cards">
                      {lane.tasks.map((task) => (
                        <InboxCard
                          key={task.id}
                          task={task}
                          now={now}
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
                          onCommand={(action) =>
                            command.mutate({ task, action })
                          }
                          onEdit={() => setEditing(task)}
                        />
                      ))}
                    </ul>
                  ) : (
                    <p className="aic__empty">Nothing here</p>
                  )}
                </section>
              ))}
            </div>
          </ScrollArea>
        )}
        <span className="aic__sr" aria-live="polite">
          {tasks.data
            ? `${needCount} ${needCount === 1 ? "needs" : "need"} you, ${runningCount} running`
            : ""}
        </span>
      </div>
      {editing || creatingFromWorkflow ? (
        <TaskEditor
          detail={editing && editing !== "new" ? editing : undefined}
          initialWorkflowId={
            creatingFromWorkflow
              ? (requestedWorkflowId ?? undefined)
              : undefined
          }
          projects={projects.data?.items ?? []}
          processes={processes.data?.items ?? []}
          onClose={closeEditor}
          onSaved={async (task, started) => {
            closeEditor();
            setOpenId(task.id);
            setNotice({ task, started });
            await Promise.all([
              client.invalidateQueries({ queryKey: taskKeys.all }),
              client.invalidateQueries({ queryKey: projectKeys.all }),
            ]);
          }}
        />
      ) : null}
      {notice ? (
        <TaskNotice
          key={`${notice.task.id}:${notice.started}`}
          started={notice.started}
          pending={command.isPending}
          onAction={() =>
            command.mutate({
              // The list holds the latest version once planning moves it on.
              task:
                tasks.data?.items.find((task) => task.id === notice.task.id) ??
                notice.task,
              action: notice.started ? "cancel" : "start",
            })
          }
          onDismiss={clearNotice}
        />
      ) : null}
    </section>
  );
}

/** A compact List row: title, age and a mark per phase. */
function TaskRow({
  task,
  now,
  current,
  onSelect,
}: {
  task: TaskSummary;
  now: number;
  current: boolean;
  onSelect: () => void;
}) {
  const tag = taskTag(task);
  const live = isActiveTask(task.state) || task.state === "needs_attention";
  return (
    <button
      type="button"
      className="aic-row outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
      data-st={statusOf(task.state)}
      aria-current={current}
      onClick={onSelect}
    >
      <b title={task.title}>{task.title}</b>
      <time>
        {live
          ? duration(task.startedAt ?? task.createdAt, now)
          : ago(task.updatedAt, now)}
      </time>
      <span className="aic-strip" aria-label={tag.label}>
        {taskStrip(task).map((mark, index) => (
          <i key={index} data-st={mark} />
        ))}
        <span>{tag.label}</span>
      </span>
    </button>
  );
}

// Confirms a new Task and offers the one follow-up it allows: undo a started
// Task, or start a saved draft.
function TaskNotice({
  started,
  pending,
  onAction,
  onDismiss,
}: {
  started: boolean;
  pending: boolean;
  onAction: () => void;
  onDismiss: () => void;
}) {
  useEffect(() => {
    const timer = window.setTimeout(onDismiss, 8000);
    return () => window.clearTimeout(timer);
  }, [onDismiss]);
  return (
    <div className="aic__notice" role="status">
      <CircleCheck aria-hidden="true" />
      <span>
        {started
          ? "Task created. The coordinator is planning it."
          : "Draft saved to Needs you."}
      </span>
      <Button size="sm" variant="ghost" disabled={pending} onClick={onAction}>
        {started ? "Undo" : "Start"}
      </Button>
    </div>
  );
}

function stateText(task: TaskSummary, status: Status, now: number) {
  if (status === "waiting")
    return ["Waiting for you · ", duration(task.updatedAt, now)];
  if (status === "running")
    return [
      `${stateLabel(task.state)} · `,
      duration(task.startedAt ?? task.updatedAt, now),
    ];
  if (status === "done")
    return task.startedAt
      ? ["Done in ", duration(task.startedAt, Date.parse(task.updatedAt))]
      : ["Done", ""];
  return [stateLabel(task.state), ""];
}

function InboxCard({
  task,
  now,
  open,
  onToggle,
  busy,
  pendingAction,
  onCommand,
  onEdit,
}: {
  task: TaskSummary;
  now: number;
  open: boolean;
  onToggle: () => void;
  busy: boolean;
  pendingAction?: Action;
  onCommand: (action: Action) => void;
  onEdit: () => void;
}) {
  const foldId = `${useId()}-fold`;
  const status = statusOf(task.state);
  const [word, time] = stateText(task, status, now);
  const preparation =
    task.preparation &&
    !["approved", "cancelled"].includes(task.preparation.state)
      ? task.preparation
      : null;
  const operatorStep =
    task.state === "needs_attention" && preparation?.state === "asking"
      ? "Answer"
      : task.state === "needs_attention" && preparation?.state === "proposed"
        ? "Review proposal"
        : null;
  const desc = preparation
    ? preparation.idea
    : status === "waiting"
      ? reasonText(task.reason) || task.request
      : status === "done" && task.result
        ? task.result
        : task.request;
  const [seen, setSeen] = useState(open);
  if (open && !seen) setSeen(true);
  return (
    <li
      className="aic__card"
      data-id={task.id}
      data-status={status}
      data-open={open || undefined}
    >
      <button
        type="button"
        className="aic__card-main outline-none focus-visible:ring-2 focus-visible:ring-ring/65"
        aria-expanded={open}
        aria-controls={foldId}
        onClick={onToggle}
      >
        <span className="aic__title-row">
          <span className="aic__spark">
            <SparkIcon />
          </span>
          <span className="aic__title">{task.title}</span>
        </span>
        <span className="aic__desc">{desc}</span>
        <span className="aic__foot">
          <span className="aic__state" data-status={status}>
            <span
              className="aic__state-icon"
              data-status={status}
              aria-hidden="true"
            >
              <StateIcon status={status} />
            </span>
            <span>
              <span className="aic__state-word">{word}</span>
              {time}
            </span>
          </span>
          <span className="aic__meta">
            <span title="Phases">
              <PhasesIcon />
              {task.phaseCount}
            </span>
          </span>
        </span>
      </button>
      <div
        id={foldId}
        className="aic__fold"
        data-open={open || undefined}
        inert={!open}
      >
        <div className="aic__clip">
          <div className="aic__more">
            {preparation ? (
              <p className="aic__agent">
                Rex is preparing this task. Nothing runs until you approve what
                to do.
              </p>
            ) : (
              <>
                {status !== "waiting" ? (
                  <p className="aic__agent">{coordinatorLine(task)}</p>
                ) : null}
                {task.criteria.length ? (
                  <>
                    <h4 className="aic__label">Done when</h4>
                    <ul className="aic__criteria">
                      {task.criteria.map((criterion, index) => (
                        <li key={index}>
                          <CircleCheck aria-hidden="true" />
                          {criterion}
                        </li>
                      ))}
                    </ul>
                  </>
                ) : null}
                {task.state === "draft" ? (
                  <>
                    <h4 className="aic__label">How it runs</h4>
                    <p className="aic__agent">{howItRuns(task)}</p>
                  </>
                ) : null}
              </>
            )}
            {seen && !preparation ? <CardSteps task={task} now={now} /> : null}
            <div className="aic__actions">
              {task.state === "draft" ? (
                <>
                  <Button variant="outline" disabled={busy} onClick={onEdit}>
                    Edit draft
                  </Button>
                  <Button disabled={busy} onClick={() => onCommand("start")}>
                    {pendingAction === "start" ? "Starting…" : "Start"}
                  </Button>
                </>
              ) : null}
              {["planning", "running", "needs_attention"].includes(
                task.state,
              ) ? (
                <Button
                  variant="outline"
                  disabled={busy}
                  onClick={() => onCommand("cancel")}
                >
                  {pendingAction === "cancel" ? "Cancelling…" : "Cancel"}
                </Button>
              ) : null}
              {operatorStep ? (
                <Link
                  className={buttonVariants()}
                  to={`/tasks/${encodeURIComponent(task.id)}`}
                >
                  {operatorStep}
                </Link>
              ) : task.state === "needs_attention" ? (
                <Button disabled={busy} onClick={() => onCommand("resume")}>
                  {pendingAction === "resume" ? "Resuming…" : "Resume"}
                </Button>
              ) : null}
              <Link
                className={buttonVariants({ variant: "outline" })}
                to={`/tasks/${encodeURIComponent(task.id)}`}
              >
                Open
              </Link>
            </div>
          </div>
        </div>
      </div>
    </li>
  );
}

function stepText(phase: TaskPhase) {
  const name = phase.process?.name || `Phase ${phase.ordinal + 1}`;
  return phase.summary
    ? `${name}: ${phase.summary}`
    : `${name} – ${phase.state.replaceAll("_", " ")}`;
}

function CardSteps({ task, now }: { task: TaskSummary; now: number }) {
  const detail = useQuery({
    queryKey: taskKeys.detail(task.id),
    queryFn: ({ signal }) => tasksApi.get(task.id, signal),
    refetchInterval: isActiveTask(task.state) ? 2000 : false,
  });
  if (detail.isPending)
    return (
      <p className="aic__note" role="status">
        <Spinner /> Loading steps…
      </p>
    );
  if (detail.isError)
    return (
      <p className="aic__note">
        Unable to load steps.{" "}
        <Button
          variant="link"
          size="inline"
          onClick={() => void detail.refetch()}
        >
          Retry
        </Button>
      </p>
    );
  const phases = [...detail.data.phases]
    .sort((a, b) => a.ordinal - b.ordinal)
    .slice(-4);
  if (!phases.length) return <p className="aic__note">No steps yet.</p>;
  return (
    <ol className="aic__steps">
      {phases.map((phase, index) => (
        <li
          key={phase.id}
          data-last={index === phases.length - 1 ? "" : undefined}
        >
          <span>{stepText(phase)}</span>
          <time dateTime={phase.updatedAt}>{ago(phase.updatedAt, now)}</time>
        </li>
      ))}
    </ol>
  );
}

function SparkIcon() {
  return <SparklesIcon size={16} aria-hidden="true" />;
}

function PhasesIcon() {
  return <Layers2Icon size={12} aria-hidden="true" />;
}

function StateIcon({ status }: { status: Status }) {
  if (status === "running") return <LoaderCircleIcon size={12} />;
  if (status === "waiting")
    return <TriangleIcon size={12} fill="currentColor" />;
  if (status === "draft") return <CircleIcon size={12} />;
  return <CircleIcon size={12} fill="currentColor" />;
}
