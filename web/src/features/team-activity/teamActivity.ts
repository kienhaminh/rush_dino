import type { MessageState, TeamMessage } from "./api";

/** One palette for a message's state, shared by the timeline and the map. */
export const messageStatus: Record<
  MessageState,
  {
    label: string;
    badge: "outline" | "destructive" | "secondary";
  }
> = {
  // Badges stay neutral apart from failures: queued is outline, processing
  // and processed are secondary, failed is destructive. The blue for queued
  // and running work is on the diagram's arrows and dots, not the badges.
  pending: { label: "Queued", badge: "outline" },
  processing: { label: "Processing", badge: "secondary" },
  processed: { label: "Processed", badge: "secondary" },
  failed: { label: "Failed", badge: "destructive" },
};

export type SequenceRow = {
  message: TeamMessage;
  /** Lane indexes of the sender and the receiver. */
  from: number;
  to: number;
  reply: boolean;
  /** Set on the first message of each day. */
  day?: string;
};

/**
 * Lays the exchanges out as a sequence diagram: one lane per agent that
 * talks (Dino first, then the roster order, then anyone else), and one row
 * per message, oldest at the top.
 */
export function sequenceLayout(
  messages: TeamMessage[],
  roster: string[],
  keep = "",
): { lanes: string[]; rows: SequenceRow[] } {
  const talking = new Set(messages.flatMap((m) => [m.from_agent, m.to_agent]));
  if (keep) talking.add(keep);
  const lanes = ["main", ...roster].filter(
    (id, i, all) => talking.has(id) && all.indexOf(id) === i,
  );
  for (const id of talking) if (!lanes.includes(id)) lanes.push(id);
  const ordered = [...messages].sort(
    (a, b) => Date.parse(a.created_at) - Date.parse(b.created_at),
  );
  let lastDay = "";
  const rows = ordered.map((message) => {
    const date = new Date(message.created_at);
    const day = Number.isNaN(date.getTime())
      ? ""
      : date.toLocaleDateString("en-US", {
          weekday: "short",
          month: "short",
          day: "numeric",
        });
    const row: SequenceRow = {
      message,
      from: lanes.indexOf(message.from_agent),
      to: lanes.indexOf(message.to_agent),
      reply: !!message.reply_to_message_id,
    };
    if (day && day !== lastDay) row.day = day;
    lastDay = day || lastDay;
    return row;
  });
  return { lanes, rows };
}

export type SequenceItem =
  | { kind: "row"; row: SequenceRow }
  | {
      kind: "burst";
      /** The first message's id, stable while the burst grows. */
      id: string;
      rows: SequenceRow[];
      /** The two lanes, left to right. */
      from: number;
      to: number;
      state: MessageState;
      /** How many messages are in each state that needs attention. */
      flagged: { state: MessageState; count: number }[];
    };

const urgency: MessageState[] = [
  "failed",
  "processing",
  "pending",
  "processed",
];

/**
 * Folds runs of back-and-forth between one pair of agents into bursts, so
 * a minute of acknowledgements reads as one row. A run needs `min`
 * messages, each within `gap` of the last, on one day.
 */
export function bursts(
  rows: SequenceRow[],
  gap = 60_000,
  min = 3,
): SequenceItem[] {
  const pair = (r: SequenceRow) => [r.from, r.to].sort((a, b) => a - b);
  const runs: SequenceRow[][] = [];
  for (const row of rows) {
    const run = runs[runs.length - 1];
    const prev = run?.[run.length - 1];
    const same =
      prev &&
      !row.day &&
      pair(prev).join() === pair(row).join() &&
      Date.parse(row.message.created_at) -
        Date.parse(prev.message.created_at) <=
        gap;
    if (same) run.push(row);
    else runs.push([row]);
  }
  return runs.flatMap((run): SequenceItem[] => {
    if (run.length < min) return run.map((row) => ({ kind: "row", row }));
    const [from, to] = pair(run[0]!) as [number, number];
    const states = new Set(run.map((r) => r.message.state));
    const flagged = urgency
      .filter((state) => state !== "processed")
      .map((state) => ({
        state,
        count: run.filter((r) => r.message.state === state).length,
      }))
      .filter((f) => f.count > 0);
    return [
      {
        kind: "burst",
        id: run[0]!.message.id,
        rows: run,
        from,
        to,
        state: urgency.find((state) => states.has(state)) ?? "processed",
        flagged,
      },
    ];
  });
}

export function clockTime(value: string) {
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? ""
    : date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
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

/** "Fri, Oct 9 · 14:40:23": the day and the clock to the second. */
export function exactTime(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  const day = date.toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
  });
  const clock = date.toLocaleTimeString("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
  return `${day} · ${clock}`;
}

const hour = 3_600_000;
/** How far back the feed reaches; "" shows all history. */
export const timeRanges = [
  { value: "", label: "Any time", span: 0 },
  { value: "1h", label: "Last hour", span: hour },
  { value: "24h", label: "Last 24 hours", span: 24 * hour },
  { value: "7d", label: "Last 7 days", span: 7 * 24 * hour },
  { value: "30d", label: "Last 30 days", span: 30 * 24 * hour },
] as const;

/** The earliest message time for a range, measured back from `now`. */
export function sinceFor(range: string, now = Date.now()) {
  const span = timeRanges.find((r) => r.value === range)?.span;
  return span ? new Date(now - span).toISOString() : null;
}
