import { expect, test } from "bun:test";
import {
  bursts,
  exactTime,
  messageStatus,
  relativeTime,
  sequenceLayout,
  sinceFor,
  timeRanges,
} from "./teamActivity";
import type { TeamMessage } from "./api";

function message(
  id: string,
  from: string,
  to: string,
  at: string,
  reply: string | null = null,
): TeamMessage {
  return {
    id,
    from_agent: from,
    to_agent: to,
    content: "",
    read: false,
    created_at: at,
    state: "processed",
    reply_to_message_id: reply,
    failure_reason: null,
  };
}

// The feed arrives newest first.
const feed = [
  message("m3", "stego", "rex", "2026-10-21T10:05:00Z", "m2"),
  message("m2", "rex", "stego", "2026-10-21T10:03:00Z"),
  message("m1", "main", "rex", "2026-10-20T09:00:00Z"),
];

test("lanes: Dino first, then teammates in roster order, only those who talk", () => {
  const { lanes } = sequenceLayout(feed, ["bronto", "rex", "stego"]);
  expect(lanes).toEqual(["main", "rex", "stego"]);
});

test("a filtered agent keeps its lane even when it said nothing", () => {
  const { lanes } = sequenceLayout(feed, ["bronto", "rex", "stego"], "bronto");
  expect(lanes).toContain("bronto");
});

test("someone outside the roster gets a lane after the team", () => {
  const { lanes } = sequenceLayout(
    [message("m9", "operator", "rex", "2026-10-21T10:00:00Z")],
    ["rex"],
  );
  expect(lanes).toEqual(["rex", "operator"]);
});

test("rows read oldest to newest, with lane indexes and a day break", () => {
  const { rows } = sequenceLayout(feed, ["rex", "stego"]);
  expect(rows.map((r) => [r.message.id, r.from, r.to, r.reply])).toEqual([
    ["m1", 0, 1, false],
    ["m2", 1, 2, false],
    ["m3", 2, 1, true],
  ]);
  expect(rows.map((r) => !!r.day)).toEqual([true, true, false]);
});

test("the timeline and the lanes share one status palette", () => {
  expect(messageStatus.processing.badge).toBe("positive");
  expect(messageStatus.pending.badge).toBe("attention");
  expect(messageStatus.failed.badge).toBe("destructive");
  expect(messageStatus.processed.label).toBe("Processed");
});

test("times read relative to now", () => {
  const now = Date.parse("2026-10-21T10:00:00Z");
  const ago = (ms: number) =>
    relativeTime(new Date(now - ms).toISOString(), now);
  expect(ago(20_000)).toBe("just now");
  expect(ago(5 * 60_000)).toBe("5m ago");
  expect(ago(3 * 3_600_000)).toBe("3h ago");
  expect(ago(26 * 3_600_000)).toBe("yesterday");
  expect(ago(4 * 86_400_000)).toBe("4d ago");
  expect(relativeTime("2026-09-01T10:00:00Z", now)).toMatch(/Sep/);
  expect(relativeTime("not a date", now)).toBe("not a date");
});

test("a message's exact time reads to the second", () => {
  const at = new Date(2026, 9, 9, 14, 40, 23).toISOString();
  expect(exactTime(at)).toBe("Fri, Oct 9 · 14:40:23");
  expect(exactTime("not a date")).toBe("not a date");
});

test("a time range becomes the earliest time to show", () => {
  const now = Date.parse("2026-10-21T12:00:00.000Z");
  expect(timeRanges.map((r) => r.value)).toEqual([
    "",
    "1h",
    "24h",
    "7d",
    "30d",
  ]);
  expect(sinceFor("", now)).toBeNull();
  expect(sinceFor("1h", now)).toBe("2026-10-21T11:00:00.000Z");
  expect(sinceFor("24h", now)).toBe("2026-10-20T12:00:00.000Z");
  expect(sinceFor("7d", now)).toBe("2026-10-14T12:00:00.000Z");
  expect(sinceFor("unknown", now)).toBeNull();
});

function at(id: string, from: string, to: string, second: number) {
  const time = new Date(Date.UTC(2026, 9, 21, 10, 0, second)).toISOString();
  return message(id, from, to, time);
}

test("back-and-forth between one pair folds into a burst", () => {
  const { rows } = sequenceLayout(
    [
      at("a1", "rex", "bronto", 0),
      at("a2", "bronto", "rex", 2),
      at("a3", "rex", "bronto", 4),
      at("a4", "bronto", "rex", 6),
      at("b1", "main", "rex", 8),
      at("a5", "rex", "bronto", 10),
    ].reverse(),
    ["rex", "bronto"],
  );
  const items = bursts(rows);
  expect(
    items.map((i) =>
      i.kind === "burst"
        ? `burst:${i.rows.map((r) => r.message.id).join(",")}`
        : i.row.message.id,
    ),
  ).toEqual(["burst:a1,a2,a3,a4", "b1", "a5"]);
  const first = items[0]!;
  expect(first.kind === "burst" && [first.id, first.from, first.to]).toEqual([
    "a1",
    1,
    2,
  ]);
});

test("a burst needs three messages, close in time, on one day", () => {
  const two = sequenceLayout(
    [at("a1", "rex", "bronto", 0), at("a2", "bronto", "rex", 2)],
    ["rex", "bronto"],
  ).rows;
  expect(bursts(two).every((i) => i.kind === "row")).toBe(true);
  const spread = sequenceLayout(
    [
      at("a1", "rex", "bronto", 0),
      at("a2", "bronto", "rex", 2),
      message("a3", "rex", "bronto", "2026-10-21T10:05:00Z"),
    ],
    ["rex", "bronto"],
  ).rows;
  expect(bursts(spread).every((i) => i.kind === "row")).toBe(true);
});

test("a burst shows its most urgent state", () => {
  const rows = sequenceLayout(
    [
      { ...at("a1", "rex", "bronto", 0), state: "processing" as const },
      { ...at("a2", "bronto", "rex", 2), state: "failed" as const },
      at("a3", "rex", "bronto", 4),
    ],
    ["rex", "bronto"],
  ).rows;
  const [burst] = bursts(rows);
  expect(burst?.kind === "burst" && burst.state).toBe("failed");
  // Counted per state, so one failure doesn't read as the whole run failing.
  expect(burst?.kind === "burst" && burst.flagged).toEqual([
    { state: "failed", count: 1 },
    { state: "processing", count: 1 },
  ]);
});
