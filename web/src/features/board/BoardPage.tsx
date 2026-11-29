import { useMemo, useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDownIcon } from "lucide-react";
import { AsyncContent } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { ScrollArea } from "@/components/ui/scroll-area";
import { StatusDot } from "@/components/ui/status-dot";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import {
  BOARD_COLUMNS,
  PRIORITY_OPTIONS,
  boardApi,
  boardKeys,
  type BotTask,
  type BotTaskPriority,
  type BotTaskStatus,
} from "./api";
import { AgentLabel, PriorityBadge, PriorityBars } from "./TaskLabels";
import { TaskDrawer } from "./TaskDrawer";
import {
  agentName,
  priorityLabel,
  statusTone,
  visibleTaskLabels,
} from "./taskMeta";

type FilterOption<T extends string> = {
  value: T;
  label: ReactNode;
};

function toggleSelection<T extends string>(prev: readonly T[], value: T): T[] {
  return prev.includes(value)
    ? prev.filter((item) => item !== value)
    : [...prev, value];
}

export function BoardPage() {
  const [search, setSearch] = useState("");
  const [selectedBots, setSelectedBots] = useState<string[]>([]);
  const [selectedPriorities, setSelectedPriorities] = useState<
    BotTaskPriority[]
  >([]);
  const [openTaskId, setOpenTaskId] = useState<string | null>(null);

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
      if (selectedBots.length > 0) {
        const matchesBot = task.assignedAgent
          ? selectedBots.includes(task.assignedAgent)
          : selectedBots.includes("unassigned");
        if (!matchesBot) return false;
      }
      if (
        selectedPriorities.length > 0 &&
        !selectedPriorities.includes(task.priority)
      ) {
        return false;
      }
      if (!term) return true;
      return (
        task.title.toLowerCase().includes(term) ||
        task.description.toLowerCase().includes(term) ||
        visibleTaskLabels(task.labels).some((label) =>
          label.toLowerCase().includes(term),
        )
      );
    });
  }, [allTasks, search, selectedBots, selectedPriorities]);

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

  const botOptions = useMemo<FilterOption<string>[]>(
    () => [
      { value: "unassigned", label: <AgentLabel agents={agentMap} size={16} /> },
      {
        value: "main",
        label: <AgentLabel id="main" agents={agentMap} size={16} />,
      },
      ...peerAgents.map((agent) => ({
        value: agent.id,
        label: <AgentLabel id={agent.id} agents={agentMap} size={16} />,
      })),
    ],
    [agentMap, peerAgents],
  );

  const priorityOptions = useMemo<FilterOption<BotTaskPriority>[]>(
    () =>
      PRIORITY_OPTIONS.map((option) => ({
        value: option.value,
        label: (
          <span className="flex items-center gap-2">
            <PriorityBars priority={option.value} />
            <span>{option.label}</span>
          </span>
        ),
      })),
    [],
  );

  const hasFilters =
    Boolean(search.trim()) ||
    selectedBots.length > 0 ||
    selectedPriorities.length > 0;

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
        <MultiFilterDropdown
          ariaLabel="Filter by bot"
          options={botOptions}
          selected={selectedBots}
          onToggle={(id) => setSelectedBots((prev) => toggleSelection(prev, id))}
          onClear={() => setSelectedBots([])}
          renderTriggerLabel={(selected) => {
            const [first] = selected;
            if (!first) return "All bots";
            if (selected.length === 1) {
              return first === "unassigned" ? (
                "Unassigned"
              ) : (
                <AgentLabel id={first} agents={agentMap} size={16} />
              );
            }
            const avatarIds = selected
              .filter((id) => id !== "unassigned")
              .slice(0, 3);
            return (
              <span className="flex items-center gap-1.5">
                {avatarIds.length > 0 ? (
                  <span className="flex items-center -space-x-1">
                    {avatarIds.map((id) => (
                      <AgentAvatar
                        key={id}
                        id={id}
                        name={agentName(id, agentMap)}
                        avatar={agentMap.get(id)?.avatar}
                        size={16}
                      />
                    ))}
                  </span>
                ) : null}
                <span>{selected.length} bots</span>
              </span>
            );
          }}
        />
        <MultiFilterDropdown
          ariaLabel="Filter by priority"
          options={priorityOptions}
          selected={selectedPriorities}
          onToggle={(priority) =>
            setSelectedPriorities((prev) => toggleSelection(prev, priority))
          }
          onClear={() => setSelectedPriorities([])}
          renderTriggerLabel={(selected) => {
            const [first] = selected;
            if (!first) return "All priorities";
            if (selected.length === 1) return priorityLabel(first);
            return `${selected.length} priorities`;
          }}
        />
        {hasFilters ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            onClick={() => {
              setSearch("");
              setSelectedBots([]);
              setSelectedPriorities([]);
            }}
          >
            Reset
          </Button>
        ) : null}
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
                  className="flex min-h-0 flex-col rounded-xl bg-item p-2"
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
                            onOpen={() => setOpenTaskId(task.id)}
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
  onOpen,
}: {
  task: BotTask;
  agents: ReadonlyMap<string, Agent>;
  selected: boolean;
  onOpen: () => void;
}) {
  const labels = visibleTaskLabels(task.labels);
  return (
    <article
      className="flex cursor-pointer flex-col gap-2 rounded-lg bg-item-raised p-3 text-foreground transition-[background-color,box-shadow] duration-150 ease-out hover:bg-muted data-[selected=true]:ring data-[selected=true]:ring-signal data-[selected=true]:ring-inset"
      data-selected={selected ? "true" : undefined}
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
        {labels.map((label) => (
          <Badge key={label} variant="outline">
            {label}
          </Badge>
        ))}
      </div>

      <div className="flex min-w-0 items-center gap-2 text-sm text-muted-foreground">
        <AgentLabel id={task.assignedAgent} agents={agents} />
      </div>
    </article>
  );
}

function MultiFilterDropdown<T extends string>({
  ariaLabel,
  options,
  selected,
  onToggle,
  onClear,
  renderTriggerLabel,
}: {
  ariaLabel: string;
  options: readonly FilterOption<T>[];
  selected: readonly T[];
  onToggle: (value: T) => void;
  onClear: () => void;
  renderTriggerLabel: (selected: readonly T[]) => ReactNode;
}) {
  const active = selected.length > 0;
  return (
    <Popover>
      <PopoverTrigger
        render={
          <Button
            type="button"
            variant="outline"
            aria-label={ariaLabel}
            aria-pressed={active || undefined}
          />
        }
      >
        <span className="flex min-w-0 items-center gap-1.5 truncate">
          {renderTriggerLabel(selected)}
        </span>
        <ChevronDownIcon data-icon="inline-end" />
      </PopoverTrigger>
      <PopoverContent density="compact" align="start" className="w-56">
        <div
          role="listbox"
          aria-label={ariaLabel}
          aria-multiselectable="true"
          className="flex max-h-64 flex-col gap-0.5 overflow-y-auto"
        >
          {options.map((option) => {
            const checked = selected.includes(option.value);
            return (
              <button
                key={option.value}
                type="button"
                role="option"
                aria-selected={checked}
                className="flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-md px-2 text-left text-sm text-foreground transition-colors duration-100 hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
                onClick={() => onToggle(option.value)}
              >
                <span
                  aria-hidden="true"
                  data-checked={checked ? "true" : undefined}
                  className="flex size-4 shrink-0 items-center justify-center rounded-sm bg-transparent text-signal-foreground ring-1 ring-input ring-inset transition-colors data-[checked=true]:bg-signal data-[checked=true]:ring-0"
                >
                  {checked ? <Check className="size-3" /> : null}
                </span>
                <span className="min-w-0 flex-1 truncate">{option.label}</span>
              </button>
            );
          })}
        </div>
        {active ? (
          <div className="border-t border-hair pt-1">
            <button
              type="button"
              className="flex h-7 w-full cursor-pointer items-center justify-center rounded-md text-xs font-medium text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
              onClick={onClear}
            >
              Clear
            </button>
          </div>
        ) : null}
      </PopoverContent>
    </Popover>
  );
}
