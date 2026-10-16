import type { TaskState } from "./api";

export function stateLabel(state: TaskState) {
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

export function stateVariant(
  state: TaskState,
): "default" | "secondary" | "outline" | "destructive" {
  if (state === "completed") return "secondary";
  if (state === "needs_attention") return "destructive";
  if (state === "planning" || state === "running") return "default";
  return "outline";
}

export function reasonText(value: string | null) {
  if (!value) return null;
  return value.replaceAll("_", " ");
}

export function isActiveTask(state: TaskState) {
  return state === "planning" || state === "running" || state === "cancelling";
}
