import { Badge } from "@/components/ui/badge";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import { MascotAvatar } from "@/components/conversation/MascotAvatar";
import type { BotTaskPriority } from "./api";
import { agentName, priorityLabel } from "./taskMeta";

export function PriorityBadge({ priority }: { priority: BotTaskPriority }) {
  return (
    <Badge
      // The bars carry the level; only urgent takes a colour.
      variant={priority === "urgent" ? "destructive" : "outline"}
    >
      <PriorityBars priority={priority} />
      {priorityLabel(priority)}
    </Badge>
  );
}

/** Signal bars: one per step above low; urgent fills all three. */
export function PriorityBars({ priority }: { priority: BotTaskPriority }) {
  const level = { low: 1, medium: 2, high: 3, urgent: 3 }[priority];
  return (
    <span className="board-priority-bars" aria-hidden="true">
      {[1, 2, 3].map((bar) => (
        <i key={bar} data-on={bar <= level ? "true" : undefined} />
      ))}
    </span>
  );
}

/** An avatar and name for an assignee or author; "Unassigned" when empty. */
export function AgentLabel({
  id,
  agents,
  size = 18,
}: {
  id?: string | null;
  agents: ReadonlyMap<string, Agent>;
  size?: number;
}) {
  if (!id) {
    return <span className="text-subtle-foreground">Unassigned</span>;
  }
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      {id === "main" ? (
        <MascotAvatar size={size} />
      ) : id === "operator" ? null : (
        <AgentAvatar
          id={id}
          name={agentName(id, agents)}
          avatar={agents.get(id)?.avatar}
          size={size}
        />
      )}
      <span className="truncate">{agentName(id, agents)}</span>
    </span>
  );
}

const timeFormat = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

export function TaskTime({ value }: { value?: string | null }) {
  if (!value) return <span className="text-subtle-foreground">—</span>;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return <span>{value}</span>;
  return (
    <time className="board-time" dateTime={value} title={date.toString()}>
      {timeFormat.format(date)}
    </time>
  );
}
