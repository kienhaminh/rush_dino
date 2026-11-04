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
  "state" | "reason" | "workflowSelection" | "currentProcessName"
>;

// One sentence on who holds the Task and what happens next.
export function coordinatorLine(task: TaskLine) {
  switch (task.state) {
    case "draft":
      return "Not started. The coordinator picks it up when you start it.";
    case "planning":
      return "The coordinator is planning the Workflow.";
    case "running":
      return task.workflowSelection === "pinned" && task.currentProcessName
        ? `Runs on ${task.currentProcessName}.`
        : "The coordinator runs the Workflow and plans steps as needed.";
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
    ? `Uses ${task.currentProcessName ?? "the chosen Workflow"}.`
    : "The coordinator chooses a Workflow for this Task.";
}
