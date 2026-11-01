import type { TaskState, TaskSummary } from "./api";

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

type TaskLine = Pick<
  TaskSummary,
  "state" | "reason" | "workflowSelection" | "currentProcessName" | "phaseCount"
>;

// One sentence on who holds the Task and what happens next.
export function coordinatorLine(task: TaskLine) {
  switch (task.state) {
    case "draft":
      return "Not started. The coordinator picks it up when you start it.";
    case "planning":
      return task.phaseCount
        ? "The coordinator is planning the next phase from the last result."
        : "The coordinator picked this up and is planning the first phase.";
    case "running":
      return task.workflowSelection === "pinned" && task.currentProcessName
        ? `Runs Phase ${task.phaseCount || 1} on ${task.currentProcessName}. Its steps stay fixed for this run.`
        : "The coordinator runs it flexibly, planning each phase from the last result.";
    case "needs_attention":
      return reasonText(task.reason) ?? "Waiting for you before it continues.";
    case "completed":
      return "The coordinator checked the result against Done when. The task is done.";
    case "cancelling":
      return "Cancelling the running work.";
    case "cancelled":
      return "Cancelled. No more work runs.";
  }
}

export function howItRuns(task: TaskLine) {
  return task.workflowSelection === "pinned"
    ? `Uses ${task.currentProcessName ?? "the chosen Workflow"}; its steps stay fixed.`
    : "The coordinator decides: a Workflow or the team, adapted to this Task.";
}
