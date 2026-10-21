import { expect, test } from "bun:test";
import {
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
