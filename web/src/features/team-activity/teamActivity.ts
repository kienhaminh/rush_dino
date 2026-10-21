import type { MessageState, TeamMessage } from "./api";
import type { CommunicationFlow } from "./TeamNetwork";

/** One palette for a message's state, shared by the timeline and the map. */
export const messageStatus: Record<
  MessageState,
  {
    label: string;
    badge: "positive" | "attention" | "destructive" | "secondary";
    dot: string;
  }
> = {
  pending: { label: "Queued", badge: "attention", dot: "team-dot-queued" },
  processing: { label: "Processing", badge: "positive", dot: "team-dot-live" },
  processed: { label: "Processed", badge: "secondary", dot: "" },
  failed: { label: "Failed", badge: "destructive", dot: "team-dot-failed" },
};

/** Exchanges grouped by sender → receiver, the busiest pair first. */
export function teamFlows(messages: TeamMessage[]): CommunicationFlow[] {
  const pairs = new Map<string, CommunicationFlow>();
  for (const m of messages) {
    const key = JSON.stringify([m.from_agent, m.to_agent]);
    const pair = pairs.get(key) ?? {
      from: m.from_agent,
      to: m.to_agent,
      count: 0,
      working: 0,
      processing: 0,
      failed: 0,
      latest: m.id,
    };
    pair.count++;
    if (m.state === "pending" || m.state === "processing") pair.working++;
    if (m.state === "failed") pair.failed++;
    if (m.state === "processing") pair.processing++;
    pairs.set(key, pair);
  }
  return [...pairs.values()].sort(
    (a, b) => b.working - a.working || b.count - a.count,
  );
}

/** "5m ago", "yesterday", or a short date once it is older than a week. */
export function relativeTime(value: string, now = Date.now()) {
  const time = Date.parse(value);
  if (Number.isNaN(time)) return value;
  const minutes = Math.floor((now - time) / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  if (days === 1) return "yesterday";
  if (days < 7) return `${days}d ago`;
  return new Date(time).toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
  });
}

export function fullTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}
