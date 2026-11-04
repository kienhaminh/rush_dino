import type { TaskSummary } from "./api";
import { stateLabel } from "./taskState";

/** How a rail entry reads: its marker, dot and tag colour. */
export type RailStatus =
  "done" | "run" | "wait" | "failed" | "queued" | "cancelled";

export function railStatus(state: string | null | undefined): RailStatus {
  switch (state) {
    case "completed":
    case "succeeded":
    case "approved":
      return "done";
    case "failed":
    case "rejected":
      return "failed";
    case "needs_attention":
    case "waiting":
    case "paused":
      return "wait";
    case "cancelled":
    case "skipped":
      return "cancelled";
    case "planning":
    case "running":
    case "executing":
    case "validating":
    case "cancelling":
      return "run";
    default:
      return "queued";
  }
}

export function duration(from: string, to: number) {
  const seconds = Math.max(0, Math.floor((to - Date.parse(from)) / 1000));
  if (!Number.isFinite(seconds)) return "–";
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60)
    return `${minutes}m ${String(seconds % 60).padStart(2, "0")}s`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ${String(minutes % 60).padStart(2, "0")}m`;
  return `${Math.floor(hours / 24)}d ${hours % 24}h`;
}

type TaskLike = Pick<TaskSummary, "state" | "phaseCount">;

/** The Task's headline tag: its phase while it runs, else its state. */
export function taskTag(task: TaskLike): {
  status: RailStatus;
  label: string;
} {
  if (["running", "planning"].includes(task.state) && task.phaseCount)
    return { status: "run", label: `Phase ${task.phaseCount}` };
  if (task.state === "needs_attention")
    return { status: "wait", label: "Needs you" };
  if (task.state === "completed") return { status: "done", label: "Done" };
  return { status: railStatus(task.state), label: stateLabel(task.state) };
}

export type StripMark = "done" | "run" | "wait" | "off" | "next";

/** One mark per phase, plus an open mark while more work may follow. */
export function taskStrip(task: TaskLike): StripMark[] {
  const marks: StripMark[] = Array.from(
    { length: Math.max(0, task.phaseCount - 1) },
    () => "done",
  );
  const last: StripMark | null =
    task.state === "completed"
      ? "done"
      : task.state === "cancelled"
        ? "off"
        : task.state === "needs_attention"
          ? "wait"
          : task.state === "draft"
            ? null
            : "run";
  if (last && (task.phaseCount || last === "run" || last === "wait"))
    marks.push(last);
  if (!["completed", "cancelled", "cancelling"].includes(task.state))
    marks.push("next");
  return marks;
}
