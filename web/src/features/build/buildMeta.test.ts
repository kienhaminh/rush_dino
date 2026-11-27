import { expect, test } from "bun:test";
import { clockTime, operatorText, sessionTitleFromPrompt } from "./buildMeta";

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

test("operatorText drops only the leading Build Session header", () => {
  expect(
    operatorText("[Build Session: s1 | Project: p | Branch: b]\n\nFix login"),
  ).toBe("Fix login");
  expect(operatorText("Fix [Build Session: x]\n\nlogin")).toBe(
    "Fix [Build Session: x]\n\nlogin",
  );
});
