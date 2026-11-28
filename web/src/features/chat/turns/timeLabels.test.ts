import { expect, test } from "bun:test";
import { timeLabel } from "./timeLabels";

const at = (day: number, hour: number, minute: number) =>
  new Date(2026, 10, day, hour, minute).toISOString();
const now = new Date(2026, 10, 28, 12, 0);

test("a label opens the day and follows a gap of 30 minutes, not a short pause", () => {
  expect(timeLabel(at(28, 9, 41), null, now)).toBe("Today 9:41");
  expect(timeLabel(at(28, 9, 55), at(28, 9, 41), now)).toBeNull();
  expect(timeLabel(at(28, 10, 25), at(28, 9, 55), now)).toBe("Today 10:25");
  expect(timeLabel(at(27, 14, 2), null, now)).toBe("Yesterday 14:02");
  expect(timeLabel(at(28, 0, 5), at(27, 23, 50), now)).toBe("Today 0:05");
});

test("an older day names its date and an unreadable time gives no label", () => {
  expect(timeLabel(at(12, 9, 41), null, now)).toMatch(/12.*9:41$/);
  expect(timeLabel("not a date", null, now)).toBeNull();
});
