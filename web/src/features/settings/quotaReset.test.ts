import { expect, test } from "bun:test";
import { quotaReset } from "./quotaReset";

const now = Date.parse("2026-11-01T00:00:00Z");
const after = (minutes: number) =>
  new Date(now + minutes * 60_000).toISOString();

test("reset countdown uses at most two units", () => {
  expect(quotaReset(after(3840), now)).toBe("Resets in 2d 16h");
  expect(quotaReset(after(125), now)).toBe("Resets in 2h 5m");
  expect(quotaReset(after(5), now)).toBe("Resets in 5m");
  expect(quotaReset(after(1440), now)).toBe("Resets in 1d");
  expect(quotaReset(after(60), now)).toBe("Resets in 1h");
});

test("reset countdown distinguishes imminent, elapsed and invalid timestamps", () => {
  expect(quotaReset(after(0.5), now)).toBe("Resets in <1m");
  expect(quotaReset(after(0), now)).toBe("Reset pending");
  expect(quotaReset(after(-10), now)).toBe("Reset pending");
  expect(quotaReset("invalid", now)).toBeNull();
});
