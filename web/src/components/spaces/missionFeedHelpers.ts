import type { Agent } from "@/features/agents/api";
import type { BotTask } from "@/features/board/api";
import type { Message } from "@/features/chat/api";

export interface BuildAgentMessage {
  id: string;
  from_agent: string;
  to_agent: string;
  content: string;
  created_at: string;
  state: string;
  kind: string;
  expected_proof?: string | null;
  boundaries?: string | null;
  reply_to_message_id?: string | null;
}

export type TimelineEntry =
  | { kind: "chat"; id: string; createdAt: string; message: Message }
  | { kind: "peer"; id: string; createdAt: string; message: BuildAgentMessage };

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

/** What the operator typed: a Build prompt without the session header the server adds for Main. */
export function operatorText(content: string): string {
  return content.replace(/^\[Build Session: [^\]\n]*\]\n\n/, "");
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
