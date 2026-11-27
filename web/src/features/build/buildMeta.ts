import type { StatusDotStatus } from "@/components/ui/status-dot";
import type { Agent } from "@/features/agents/api";
import type { BuildDispatchMode, BuildSessionStatus } from "./api";

export function statusLabel(status: BuildSessionStatus): string {
  switch (status) {
    case "intake":
      return "Intake";
    case "analyzing":
      return "Analyzing";
    case "planning":
      return "Planning";
    case "building":
      return "Building";
    case "reviewing":
      return "Reviewing";
    case "waiting_user":
      return "Waiting on you";
    case "done":
      return "Done";
    case "blocked":
      return "Blocked";
  }
}

/** Neutral unless the colour means something: blue while the team works,
 * amber when it waits on you, green when done, red when blocked. */
type StatusTone = StatusDotStatus;

export function statusTone(status: BuildSessionStatus): StatusTone {
  switch (status) {
    case "intake":
      return "idle";
    case "analyzing":
    case "planning":
    case "building":
    case "reviewing":
      return "running";
    case "waiting_user":
      return "waiting";
    case "done":
      return "done";
    case "blocked":
      return "failed";
  }
}

export function statusBadgeVariant(
  status: BuildSessionStatus,
): "default" | "attention" | "positive" | "destructive" | "outline" {
  switch (statusTone(status)) {
    case "done":
      return "positive";
    case "waiting":
      return "attention";
    case "failed":
      return "destructive";
    case "running":
      return "default";
    case "idle":
      return "outline";
  }
}

export function sessionTitleFromPrompt(prompt: string): string {
  const firstLine = prompt
    .split("\n")
    .map((line) => line.trim())
    .find(Boolean);
  if (!firstLine) return "New build session";
  return firstLine.length > 64 ? `${firstLine.slice(0, 61)}...` : firstLine;
}

export function repoNameFromPath(path: string): string {
  const normalized = path.replace(/\/+$/, "");
  const parts = normalized.split("/");
  return parts[parts.length - 1] || path;
}

/** "14:02" today, "26 Nov 14:02" on another day; the raw value when it does not parse. */
export function clockTime(iso: string, now: Date = new Date()): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const time = date.toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
  if (date.toDateString() === now.toDateString()) return time;
  const day = date.toLocaleDateString([], { day: "numeric", month: "short" });
  return `${day} ${time}`;
}

/** Display name for a bot id, including Dino and the operator. */
export function botName(
  id: string,
  agents: ReadonlyMap<string, Agent>,
): string {
  if (id === "main") return "Dino";
  if (id === "operator" || id === "user") return "You";
  return agents.get(id)?.name ?? id;
}

/** What a dispatch mode does with the operator's prompt. */
export function dispatchLabel(mode: BuildDispatchMode): string {
  return mode === "assigned_bots"
    ? "The project's auto-read bots get the prompt directly, in parallel."
    : "Main reads the project instructions and delegates to the team.";
}
