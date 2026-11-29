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

const internalLabelPattern =
  /^(build|research|office|design|mission|session|space|run|loop):/i;

/** Filters out internal system linkage labels (e.g. `build:<session_id>`) from UI display. */
export function visibleTaskLabels(labels: readonly string[]): string[] {
  return labels.filter((label) => !internalLabelPattern.test(label.trim()));
}
