import { expect, test } from "bun:test";
import { messageStatus, relativeTime, teamFlows } from "./teamActivity";
import type { TeamMessage } from "./api";

function message(
  id: string,
  from: string,
  to: string,
  state: TeamMessage["state"],
): TeamMessage {
  return {
    id,
    from_agent: from,
    to_agent: to,
    content: "",
    read: false,
    created_at: "2026-10-21T10:00:00Z",
    state,
    reply_to_message_id: null,
    failure_reason: null,
  };
}

test("flows count each sender → receiver pair, busiest first", () => {
  const flows = teamFlows([
    message("m1", "rex", "bronto", "processed"),
    message("m2", "rex", "bronto", "failed"),
    message("m3", "stego", "rex", "processing"),
  ]);
  expect(flows.map((f) => [f.from, f.to, f.count])).toEqual([
    ["stego", "rex", 1],
    ["rex", "bronto", 2],
  ]);
  expect(flows[1]?.failed).toBe(1);
  expect(flows[1]?.latest).toBe("m1");
});

test("the timeline and the map share one status palette", () => {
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
