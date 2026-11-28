import { expect, test } from "bun:test";
import { subscriptionQuota, quotaWindowLabel } from "./subscriptionQuota";
import type { Subscription } from "../api";

const usage = (values: number[], status = "available"): Subscription => ({
  profileId: "subscription",
  profileName: "Codex",
  provider: "openai",
  planType: null,
  observedAt: null,
  error: null,
  status,
  windows: values.map((usedPercent, i) => ({
    id: String(i),
    label: String(i),
    usedPercent,
    windowDurationMins: null,
    resetsAt: null,
  })),
});
test("quota reflects the tightest limit, including full and exhausted subscriptions", () => {
  expect(subscriptionQuota(usage([20, 65]))).toBe(35);
  expect(subscriptionQuota(usage([0]))).toBe(100);
  expect(subscriptionQuota(usage([100]))).toBe(0);
  expect(subscriptionQuota(usage([110]))).toBe(0);
});
test("missing, invalid and unavailable measurements do not invent quota", () => {
  expect(subscriptionQuota()).toBeNull();
  expect(subscriptionQuota(usage([]))).toBeNull();
  expect(subscriptionQuota(usage([NaN]))).toBeNull();
  expect(subscriptionQuota(usage([50], "unavailable"))).toBeNull();
  expect(subscriptionQuota(usage([50], "stale"))).toBe(50);
});

test("weekly Codex usage has a shared display label without hiding other limits", () => {
  expect(quotaWindowLabel("5-hour")).toBe("Current session");
  expect(quotaWindowLabel("7-day")).toBe("Weekly");
  expect(quotaWindowLabel("Codex 7-day")).toBe("Weekly usage");
  expect(quotaWindowLabel("Codex 5-hour")).toBe("Codex 5-hour");
  expect(quotaWindowLabel("7-day Opus")).toBe("7-day Opus");
});
