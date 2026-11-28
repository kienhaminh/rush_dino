import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRightLeft, Play } from "lucide-react";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { StatusDot } from "@/components/ui/status-dot";
import { Toggle } from "@/components/ui/toggle";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import {
  BOARD_COLUMNS,
  PRIORITY_OPTIONS,
  boardApi,
  boardKeys,
  type BotTask,
  type BotTaskStatus,
} from "./api";
import { AgentLabel, PriorityBadge } from "./TaskLabels";
import { TaskDrawer } from "./TaskDrawer";
import { statusTone } from "./taskMeta";

const priorityFilterOptions = [
  { value: "all", label: "All priorities" },
  ...PRIORITY_OPTIONS,
];
const statusOptions = BOARD_COLUMNS.map((col) => ({
  value: col.id,
  label: col.label,
}));

export function BoardPage() {
  const client = useQueryClient();
  const [search, setSearch] = useState("");
  const [agentFilter, setAgentFilter] = useState<string>("all");
  const [priorityFilter, setPriorityFilter] = useState<string>("all");
  const [openTaskId, setOpenTaskId] = useState<string | null>(null);
  const [draggingId, setDraggingId] = useState<string | null>(null);
  const [dragOverColumn, setDragOverColumn] = useState<BotTaskStatus | null>(
    null,
  );

  const tasksQuery = useQuery({
    queryKey: boardKeys.all,
    queryFn: ({ signal }) => boardApi.list(signal),
    refetchInterval: 5000,
  });

  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    refetchInterval: 10000,
    retry: 1,
  });

  const moveMutation = useMutation({
    mutationFn: ({ id, status }: { id: string; status: BotTaskStatus }) =>
      boardApi.update(id, { status }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
    },
  });

  const dispatchMutation = useMutation({
    mutationFn: (id: string) => boardApi.dispatch(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
    },
  });

  const agents = useMemo(
    () => agentsQuery.data?.items ?? [],
    [agentsQuery.data?.items],
  );
  const peerAgents = useMemo(
    () => agents.filter((agent) => agent.id !== "main"),
    [agents],
  );
  const agentMap = useMemo(() => {
    const map = new Map<string, Agent>();
    for (const agent of agents) {
      map.set(agent.id, agent);
    }
    return map;
  }, [agents]);

  const allTasks = useMemo(
    () => tasksQuery.data?.items ?? [],
    [tasksQuery.data?.items],
  );
  // The drawer follows the live row, and closes when the task is gone.
  const openTask = openTaskId
    ? allTasks.find((task) => task.id === openTaskId)
    : undefined;

  const filteredTasks = useMemo(() => {
    const term = search.trim().toLowerCase();
    return allTasks.filter((task) => {
      if (agentFilter === "unassigned" && task.assignedAgent) return false;
      if (
        agentFilter !== "all" &&
        agentFilter !== "unassigned" &&
        task.assignedAgent !== agentFilter
      ) {
        return false;
      }
      if (priorityFilter !== "all" && task.priority !== priorityFilter) {
        return false;
      }
      if (!term) return true;
      return (
        task.title.toLowerCase().includes(term) ||
        task.description.toLowerCase().includes(term) ||
        task.labels.some((label) => label.toLowerCase().includes(term))
      );
    });
  }, [allTasks, search, agentFilter, priorityFilter]);

  const tasksByColumn = useMemo(() => {
    const grouped: Record<BotTaskStatus, BotTask[]> = {
      backlog: [],
      in_progress: [],
      review: [],
      blocked: [],
      done: [],
    };
    for (const task of filteredTasks) {
      grouped[task.status].push(task);
    }
    return grouped;
  }, [filteredTasks]);

  const handleDropOnColumn = (column: BotTaskStatus) => {
    setDragOverColumn(null);
    if (!draggingId) return;
    const task = allTasks.find((t) => t.id === draggingId);
    setDraggingId(null);
    if (!task || task.status === column) return;
    moveMutation.mutate({ id: task.id, status: column });
  };

  const botFilters = [
    { id: "all", label: "All bots" },
    { id: "unassigned", label: "Unassigned" },
    { id: "main", label: "Dino" },
    ...peerAgents.map((agent) => ({ id: agent.id, label: agent.name })),
  ];

  return (
    <div
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      role="region"
      aria-label="Board"
    >
      <h1 className="sr-only">Board</h1>

      <div className="flex flex-wrap items-center gap-2 px-5 max-md:px-4">
        <div className="w-[220px] max-md:w-auto max-md:flex-[1_1_160px]">
          <Input
            aria-label="Search tasks"
            type="search"
            placeholder="Filter tasks"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
          />
        </div>
        <Select
          items={priorityFilterOptions}
          value={priorityFilter}
          onValueChange={(value) => setPriorityFilter(value ?? "all")}
        >
          <SelectTrigger aria-label="Filter by priority" className="w-36">
            <SelectValue />
          </SelectTrigger>
          <SelectContent alignItemWithTrigger={false}>
            <SelectGroup>
              {priorityFilterOptions.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <div
          className="flex min-w-0 flex-wrap gap-1 max-md:w-full max-md:flex-nowrap max-md:overflow-x-auto"
          role="group"
          aria-label="Filter by bot"
        >
          {botFilters.map((filter) => (
            <Toggle
              key={filter.id}
              className="max-md:shrink-0"
              variant="outline"
              pressed={agentFilter === filter.id}
              onPressedChange={() => setAgentFilter(filter.id)}
            >
              {filter.id === "all" || filter.id === "unassigned" ? (
                filter.label
              ) : (
                <AgentLabel id={filter.id} agents={agentMap} size={16} />
              )}
            </Toggle>
          ))}
        </div>
      </div>

      <div className="px-5 pt-2 empty:hidden max-md:px-4">
        <ErrorNotice error={moveMutation.error ?? dispatchMutation.error} />
      </div>

      <AsyncContent
        pending={tasksQuery.isPending}
        error={tasksQuery.error}
        retry={tasksQuery.refetch}
      >
        <ScrollArea horizontal className="min-h-0 flex-1">
          <div className="grid h-full grid-cols-[repeat(5,minmax(220px,1fr))] gap-3 px-5 pt-4 pb-5 max-md:grid-cols-[repeat(5,minmax(256px,82vw))] max-md:px-4 max-md:pt-3 max-md:pb-4">
            {BOARD_COLUMNS.map((col) => {
              const items = tasksByColumn[col.id];
              return (
                <section
                  key={col.id}
                  aria-label={`${col.label} column`}
                  className="flex min-h-0 flex-col rounded-xl bg-item p-2 transition-colors duration-150 ease-out data-[drag-over=true]:bg-sidebar-accent data-[drag-over=true]:ring-1 data-[drag-over=true]:ring-hair-strong data-[drag-over=true]:ring-inset"
                  data-drag-over={
                    dragOverColumn === col.id ? "true" : undefined
                  }
                  onDragOver={(event) => {
                    event.preventDefault();
                    if (dragOverColumn !== col.id) setDragOverColumn(col.id);
                  }}
                  onDragLeave={(event) => {
                    if (
                      event.relatedTarget instanceof Node &&
                      event.currentTarget.contains(event.relatedTarget)
                    ) {
                      return;
                    }
                    if (dragOverColumn === col.id) setDragOverColumn(null);
                  }}
                  onDrop={(event) => {
                    event.preventDefault();
                    handleDropOnColumn(col.id);
                  }}
                >
                  <div className="mb-2 flex h-7 items-center gap-2 px-1">
                    <StatusDot status={statusTone[col.id]} />
                    <h2 className="text-base font-medium text-foreground">
                      {col.label}
                    </h2>
                    <span className="font-mono text-xs text-subtle-foreground">
                      {items.length}
                    </span>
                  </div>

                  <ScrollArea className="min-h-0 flex-1">
                    <div className="flex flex-col gap-2">
                      {items.length === 0 ? (
                        <p className="px-1 py-2 text-sm text-subtle-foreground">
                          {col.hint}
                        </p>
                      ) : (
                        items.map((task) => (
                          <TaskCard
                            key={task.id}
                            task={task}
                            agents={agentMap}
                            selected={task.id === openTaskId}
                            dragging={task.id === draggingId}
                            dispatching={dispatchMutation.isPending}
                            onOpen={() => setOpenTaskId(task.id)}
                            onDragStart={() => setDraggingId(task.id)}
                            onDragEnd={() => {
                              setDraggingId(null);
                              setDragOverColumn(null);
                            }}
                            onMove={(status) =>
                              moveMutation.mutate({ id: task.id, status })
                            }
                            onDispatch={() => dispatchMutation.mutate(task.id)}
                          />
                        ))
                      )}
                    </div>
                  </ScrollArea>
                </section>
              );
            })}
          </div>
        </ScrollArea>
      </AsyncContent>

      {openTask ? (
        <TaskDrawer
          key={openTask.id}
          task={openTask}
          agents={agents}
          onClose={() => setOpenTaskId(null)}
        />
      ) : null}
    </div>
  );
}

function TaskCard({
  task,
  agents,
  selected,
  dragging,
  dispatching,
  onOpen,
  onDragStart,
  onDragEnd,
  onMove,
  onDispatch,
}: {
  task: BotTask;
  agents: ReadonlyMap<string, Agent>;
  selected: boolean;
  dragging: boolean;
  dispatching: boolean;
  onOpen: () => void;
  onDragStart: () => void;
  onDragEnd: () => void;
  onMove: (status: BotTaskStatus) => void;
  onDispatch: () => void;
}) {
  const canDispatch =
    !!task.assignedAgent &&
    task.status !== "in_progress" &&
    task.status !== "done";
  return (
    <article
      draggable
      className="flex cursor-pointer flex-col gap-2 rounded-lg bg-item-raised p-3 text-foreground transition-[background-color,box-shadow] duration-150 ease-out hover:bg-muted data-[dragging=true]:bg-sidebar-accent data-[dragging=true]:shadow-float data-[selected=true]:ring data-[selected=true]:ring-signal data-[selected=true]:ring-inset"
      data-selected={selected ? "true" : undefined}
      data-dragging={dragging ? "true" : undefined}
      onDragStart={(event) => {
        event.dataTransfer?.setData("text/plain", task.id);
        onDragStart();
      }}
      onDragEnd={onDragEnd}
      onClick={onOpen}
    >
      <h3 className="min-w-0">
        <button
          type="button"
          className="block w-full cursor-pointer text-left text-base font-normal leading-normal break-words text-inherit focus-visible:rounded-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          aria-haspopup="dialog"
          onClick={(event) => {
            event.stopPropagation();
            onOpen();
          }}
        >
          {task.title}
        </button>
      </h3>

      {task.description ? (
        <p className="line-clamp-2 text-sm text-muted-foreground">
          {task.description}
        </p>
      ) : null}

      <div className="flex flex-wrap gap-1">
        <PriorityBadge priority={task.priority} />
        {task.labels.map((label) => (
          <Badge key={label} variant="outline">
            {label}
          </Badge>
        ))}
      </div>

      {/* Controls here act on the card without opening it. */}
      <div
        className="flex min-w-0 cursor-default items-center gap-2 text-sm text-muted-foreground"
        onClick={(event) => event.stopPropagation()}
      >
        <AgentLabel id={task.assignedAgent} agents={agents} />
        <span className="ml-auto flex shrink-0 items-center gap-1">
          <Select
            items={statusOptions}
            value={task.status}
            onValueChange={(value) => {
              if (value && value !== task.status) {
                onMove(value as BotTaskStatus);
              }
            }}
          >
            <SelectTrigger
              variant="icon"
              aria-label={`Status for ${task.title}`}
              title="Move to…"
            >
              <ArrowRightLeft />
            </SelectTrigger>
            <SelectContent align="end" alignItemWithTrigger={false}>
              <SelectGroup>
                {statusOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
          {canDispatch ? (
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              aria-label={`Dispatch ${task.title}`}
              title="Dispatch to assigned bot"
              disabled={dispatching}
              onClick={onDispatch}
            >
              <Play />
            </Button>
          ) : null}
        </span>
      </div>
    </article>
  );
}
