import type { StatusDotStatus } from "@/components/ui/status-dot";
import type { Agent } from "@/features/agents/api";
import type { BotTask } from "@/features/board/api";
import type {
  BuildAgentMessage,
  BuildPullRequest,
  BuildSessionStatus,
} from "./api";
import type { TimelineEntry } from "./BuildMissionFeed";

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

/** "1m 04s" / "41s" between two timestamps; nothing when either is missing. */
export function durationText(
  start?: string | null,
  end?: string | null,
): string | null {
  if (!start || !end) return null;
  const ms = Date.parse(end) - Date.parse(start);
  if (!Number.isFinite(ms) || ms < 0) return null;
  const total = Math.round(ms / 1000);
  const minutes = Math.floor(total / 60);
  const seconds = total % 60;
  return minutes
    ? `${minutes}m ${String(seconds).padStart(2, "0")}s`
    : `${seconds}s`;
}

/** The bots that took part: task assignees and both ends of every team message, not the operator. */
export function sessionBotCount(
  tasks: BotTask[],
  teamMessages: BuildAgentMessage[],
): number {
  const ids = new Set<string>();
  for (const task of tasks) if (task.assignedAgent) ids.add(task.assignedAgent);
  for (const message of teamMessages) {
    ids.add(message.from_agent);
    ids.add(message.to_agent);
  }
  ids.delete("operator");
  ids.delete("user");
  return ids.size;
}

/** What the operator typed: a Build prompt without the session header the server adds for Main. */
export function operatorText(content: string): string {
  return content.replace(/^\[Build Session: [^\]\n]*\]\n\n/, "");
}

/** Bytes on disk as a short size: `512 B`, `3.4 MB`, `12 GB`. */
export function diskSize(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || value >= 10 ? 0 : 1;
  return `${value.toFixed(digits)} ${units[unit]}`;
}

/** The entry shown as the session's Result: Dino's last reply, when it is the
 * last entry, comes after at least one team post, and the team is idle. */
export function resultEntryId(
  timeline: readonly TimelineEntry[],
  working: boolean,
): string | null {
  if (working) return null;
  const last = timeline.at(-1);
  if (!last || last.kind !== "chat" || last.message.role === "user") {
    return null;
  }
  return timeline.some((entry) => entry.kind === "peer") ? last.id : null;
}

/** How many of the session's board cards are in Done. */
export function workItemsDone(tasks: readonly BotTask[]): number {
  return tasks.filter((task) => task.status === "done").length;
}

export interface PullRequestFact {
  label: string;
  tone: StatusDotStatus;
}

/** The Result's proof: the pull request, its checks and its reviews. */
export function pullRequestFacts(pr: BuildPullRequest): PullRequestFact[] {
  const facts: PullRequestFact[] = [
    {
      label: `PR #${pr.number} · ${pr.headBranch} → ${pr.baseBranch}`,
      tone: "idle",
    },
  ];
  const { checks, reviews } = pr;
  if (checks.length > 0) {
    const passed = checks.filter((check) => check.result === "passed").length;
    const failed = checks.filter(
      (check) => check.result === "failed" || check.result === "cancelled",
    ).length;
    facts.push(
      passed === checks.length
        ? { label: "Checks passed", tone: "done" }
        : failed > 0
          ? {
              label: `${failed} check${failed === 1 ? "" : "s"} failed`,
              tone: "failed",
            }
          : {
              label: `${passed}/${checks.length} checks passed`,
              tone: "running",
            },
    );
  }
  if (reviews.some((review) => review.state === "changes_requested")) {
    facts.push({ label: "Changes requested", tone: "failed" });
  } else if (reviews.some((review) => review.state === "approved")) {
    facts.push({ label: "Approved", tone: "done" });
  }
  return facts;
}
