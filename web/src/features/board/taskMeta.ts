import type { StatusDotStatus } from "@/components/ui/status-dot";
import type { Agent } from "@/features/agents/api";
import {
  BOARD_COLUMNS,
  PRIORITY_OPTIONS,
  type BotTaskPriority,
  type BotTaskStatus,
} from "./api";

/**
 * A status's dot (kit StatusDot): blue for running work, green for done,
 * neutral for queued, review and blocked work. Blocked takes no amber:
 * failed tasks sync to it too, so it is not "needs you".
 */
export const statusTone: Record<BotTaskStatus, StatusDotStatus> = {
  backlog: "idle",
  in_progress: "running",
  review: "idle",
  blocked: "idle",
  done: "done",
};

export function statusLabel(status: BotTaskStatus): string {
  return BOARD_COLUMNS.find((col) => col.id === status)?.label ?? status;
}

export function priorityLabel(priority: BotTaskPriority): string {
  return (
    PRIORITY_OPTIONS.find((opt) => opt.value === priority)?.label ?? priority
  );
}

/** Display name for an agent id, including the operator and Dino. */
export function agentName(
  id: string,
  agents: ReadonlyMap<string, Agent>,
): string {
  if (id === "main") return "Dino";
  if (id === "operator") return "You";
  return agents.get(id)?.name ?? id;
}

/** Assignee choices: Unassigned, Dino, then every peer bot. */
export function assigneeOptions(agents: readonly Agent[], current?: string) {
  const options = [
    { value: "", label: "Unassigned" },
    { value: "main", label: "Dino" },
    ...agents
      .filter((agent) => agent.id !== "main")
      .map((agent) => ({ value: agent.id, label: agent.name })),
  ];
  if (current && !options.some((opt) => opt.value === current)) {
    options.push({ value: current, label: current });
  }
  return options;
}
