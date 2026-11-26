import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { PageHeading } from "@/components/PageHeading";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { MascotAvatar } from "@/features/chat/MascotAvatar";
import {
  BOARD_COLUMNS,
  PRIORITY_OPTIONS,
  boardApi,
  boardKeys,
  type BotTask,
  type BotTaskPriority,
  type BotTaskStatus,
} from "./api";
import { TaskEditorModal } from "./TaskEditorModal";
import "./BoardPage.css";

const columnSelectClassName =
  "h-7 rounded-md border border-input bg-background px-1.5 text-xs outline-none focus-visible:border-ring";

function priorityBadgeVariant(
  priority: BotTaskPriority,
): "destructive" | "secondary" | "outline" {
  switch (priority) {
    case "urgent":
      return "destructive";
    case "high":
      return "secondary";
    default:
      return "outline";
  }
}

export function BoardPage() {
  const client = useQueryClient();
  const [search, setSearch] = useState("");
  const [agentFilter, setAgentFilter] = useState<string>("all");
  const [priorityFilter, setPriorityFilter] = useState<string>("all");
  const [editingTask, setEditingTask] = useState<BotTask | null>(null);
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

  const filteredTasks = useMemo(() => {
    const items = tasksQuery.data?.items ?? [];
    const term = search.trim().toLowerCase();
    return items.filter((task) => {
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
  }, [tasksQuery.data?.items, search, agentFilter, priorityFilter]);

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
    const task = (tasksQuery.data?.items ?? []).find((t) => t.id === draggingId);
    setDraggingId(null);
    if (!task || task.status === column) return;
    moveMutation.mutate({ id: task.id, status: column });
  };

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Board",
        className: "page",
        role: "region",
      }}
    >
      <PageHeading
        title="Board"
        subtitle="Live Kanban board managed by Dino and your peer bots."
      />

      <div className="mb-4 flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-2">
          <Input
            aria-label="Search tasks"
            placeholder="Filter by title, description, or label…"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            className="max-w-xs"
          />
          <select
            aria-label="Filter by priority"
            className={columnSelectClassName}
            value={priorityFilter}
            onChange={(event) => setPriorityFilter(event.target.value)}
          >
            <option value="all">All priorities</option>
            {PRIORITY_OPTIONS.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            type="button"
            size="sm"
            variant={agentFilter === "all" ? "secondary" : "ghost"}
            onClick={() => setAgentFilter("all")}
          >
            All bots
          </Button>
          <Button
            type="button"
            size="sm"
            variant={agentFilter === "unassigned" ? "secondary" : "ghost"}
            onClick={() => setAgentFilter("unassigned")}
          >
            Unassigned
          </Button>
          <Button
            type="button"
            size="sm"
            variant={agentFilter === "main" ? "secondary" : "ghost"}
            onClick={() => setAgentFilter("main")}
          >
            Dino
          </Button>
          {peerAgents.map((agent) => (
            <Button
              key={agent.id}
              type="button"
              size="sm"
              variant={agentFilter === agent.id ? "secondary" : "ghost"}
              onClick={() => setAgentFilter(agent.id)}
            >
              {agent.name}
            </Button>
          ))}
        </div>
      </div>

      <ErrorNotice error={moveMutation.error ?? dispatchMutation.error} />

      <AsyncContent
        pending={tasksQuery.isPending}
        error={tasksQuery.error}
        retry={tasksQuery.refetch}
      >
        <div className="board-scroll pb-3">
          <div className="board-columns gap-3">
            {BOARD_COLUMNS.map((col) => {
              const items = tasksByColumn[col.id];
              return (
                <section
                  key={col.id}
                  aria-label={`${col.label} column`}
                  className="board-column flex flex-col gap-2.5 rounded-lg p-3"
                  data-drag-over={dragOverColumn === col.id ? "true" : undefined}
                  onDragOver={(event) => {
                    event.preventDefault();
                    if (dragOverColumn !== col.id) setDragOverColumn(col.id);
                  }}
                  onDragLeave={() => {
                    if (dragOverColumn === col.id) setDragOverColumn(null);
                  }}
                  onDrop={(event) => {
                    event.preventDefault();
                    handleDropOnColumn(col.id);
                  }}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <h2 className="text-sm font-semibold text-foreground">
                        {col.label}
                      </h2>
                      <Badge variant="secondary">{items.length}</Badge>
                    </div>
                  </div>

                  {items.length === 0 ? (
                    <div className="rounded-md border border-dashed border-border p-3 text-center text-xs text-muted-foreground">
                      {col.hint}
                    </div>
                  ) : (
                    items.map((task) => {
                      const assignee = task.assignedAgent
                        ? agentMap.get(task.assignedAgent)
                        : undefined;
                      const isMain = task.assignedAgent === "main";
                      return (
                        <article
                          key={task.id}
                          draggable
                          onDragStart={() => setDraggingId(task.id)}
                          onDragEnd={() => {
                            setDraggingId(null);
                            setDragOverColumn(null);
                          }}
                          className="board-card flex flex-col gap-2 rounded-md border border-border bg-card p-3 text-left transition-colors"
                          onClick={() => setEditingTask(task)}
                        >
                          <div className="flex items-start justify-between gap-2">
                            <Badge variant={priorityBadgeVariant(task.priority)}>
                              {task.priority}
                            </Badge>
                            {task.assignedAgent &&
                            task.status !== "in_progress" &&
                            task.status !== "done" ? (
                              <Button
                                type="button"
                                size="icon-sm"
                                variant="ghost"
                                aria-label={`Dispatch ${task.title}`}
                                title="Dispatch to assigned bot"
                                disabled={dispatchMutation.isPending}
                                onClick={(event) => {
                                  event.stopPropagation();
                                  dispatchMutation.mutate(task.id);
                                }}
                              >
                                <Play className="size-3.5" />
                              </Button>
                            ) : null}
                          </div>

                          <h3 className="text-sm font-medium text-foreground">
                            {task.title}
                          </h3>

                          {task.description ? (
                            <p className="line-clamp-2 text-xs text-muted-foreground">
                              {task.description}
                            </p>
                          ) : null}

                          {task.labels.length > 0 ? (
                            <div className="flex flex-wrap gap-1">
                              {task.labels.map((label) => (
                                <Badge key={label} variant="outline">
                                  {label}
                                </Badge>
                              ))}
                            </div>
                          ) : null}

                          <div
                            className="mt-1 flex items-center justify-between gap-2 pt-1"
                            onClick={(event) => event.stopPropagation()}
                          >
                            <div className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
                              {isMain ? (
                                <>
                                  <MascotAvatar size={18} />
                                  <span className="truncate">Dino</span>
                                </>
                              ) : task.assignedAgent ? (
                                <>
                                  <AgentAvatar
                                    id={task.assignedAgent}
                                    name={assignee?.name ?? task.assignedAgent}
                                    avatar={assignee?.avatar}
                                    size={18}
                                  />
                                  <span className="truncate">
                                    {assignee?.name ?? task.assignedAgent}
                                  </span>
                                </>
                              ) : (
                                <span>Unassigned</span>
                              )}
                            </div>

                            <select
                              aria-label={`Status for ${task.title}`}
                              className={columnSelectClassName}
                              value={task.status}
                              onChange={(event) => {
                                moveMutation.mutate({
                                  id: task.id,
                                  status: event.target.value as BotTaskStatus,
                                });
                              }}
                            >
                              {BOARD_COLUMNS.map((opt) => (
                                <option key={opt.id} value={opt.id}>
                                  {opt.label}
                                </option>
                              ))}
                            </select>
                          </div>
                        </article>
                      );
                    })
                  )}
                </section>
              );
            })}
          </div>
        </div>
      </AsyncContent>

      {editingTask ? (
        <TaskEditorModal
          key={`edit-${editingTask.id}`}
          task={editingTask}
          agents={agents}
          onClose={() => setEditingTask(null)}
        />
      ) : null}
    </ScrollArea>
  );
}
