import { expect, test } from "bun:test";
import { clockTime, sessionTitleFromPrompt } from "./buildMeta";

test("clockTime shows the time today and adds the day otherwise", () => {
  const now = new Date(2026, 10, 27, 15, 0);
  expect(clockTime(new Date(2026, 10, 27, 9, 5).toISOString(), now)).toBe(
    "09:05",
  );
  const earlier = clockTime(new Date(2026, 10, 26, 14, 2).toISOString(), now);
  expect(earlier).toContain("14:02");
  expect(earlier).toContain("26");
  expect(clockTime("not a date", now)).toBe("not a date");
});

test("sessionTitleFromPrompt uses the first non-empty line", () => {
  expect(sessionTitleFromPrompt("\n  Fix login  \nmore")).toBe("Fix login");
  expect(sessionTitleFromPrompt("   ")).toBe("New build session");
});
