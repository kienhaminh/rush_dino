import { expect, test } from "bun:test";
import {
  creditRemainingPercent,
  formatSubscriptionCredits,
  hasAvailableCredits,
  isUsingCredits,
  subscriptionQuota,
  quotaWindowLabel,
} from "./subscriptionQuota";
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

test("formatSubscriptionCredits formats Codex credits, unlimited, and Claude USD extra usage", () => {
  expect(formatSubscriptionCredits()).toBeNull();
  expect(
    formatSubscriptionCredits({
      hasCredits: false,
      unlimited: false,
    }),
  ).toBeNull();
  expect(
    formatSubscriptionCredits({
      hasCredits: false,
      unlimited: true,
    }),
  ).toEqual({ label: "Credits", value: "Unlimited" });
  expect(
    formatSubscriptionCredits({
      hasCredits: true,
      unlimited: false,
      balance: 62500.5,
      unit: "credits",
    }),
  ).toEqual({ label: "Credits", value: "62,500.5 credits" });
  expect(
    formatSubscriptionCredits({
      hasCredits: true,
      unlimited: false,
      used: 143.75,
      limit: 200,
      balance: 56.25,
      unit: "usd",
    }),
  ).toEqual({ label: "Extra usage", value: "$143.75 / $200.00" });
});

test("isUsingCredits activates only when weekly quota is exhausted and credits remain", () => {
  const codexExhausted: Subscription = {
    profileId: "codex",
    profileName: "OpenAI Codex",
    provider: "openai",
    planType: "plus",
    status: "available",
    observedAt: null,
    error: null,
    windows: [
      {
        id: "codex.primary",
        label: "Codex 5-hour",
        usedPercent: 100,
        windowDurationMins: 300,
        resetsAt: null,
      },
      {
        id: "codex.secondary",
        label: "Codex 7-day",
        usedPercent: 100,
        windowDurationMins: 10080,
        resetsAt: null,
      },
    ],
    credits: {
      hasCredits: true,
      unlimited: false,
      balance: 420.5,
      unit: "credits",
    },
  };
  expect(isUsingCredits(codexExhausted)).toBe(true);
  expect(creditRemainingPercent(codexExhausted.credits)).toBeNull();

  expect(
    isUsingCredits({
      ...codexExhausted,
      windows: [
        codexExhausted.windows[0]!,
        { ...codexExhausted.windows[1]!, usedPercent: 90 },
      ],
    }),
  ).toBe(false);

  expect(
    hasAvailableCredits({ hasCredits: true, unlimited: false, balance: 0 }),
  ).toBe(false);
  expect(
    isUsingCredits({
      ...codexExhausted,
      credits: {
        hasCredits: true,
        unlimited: false,
        balance: 0,
        unit: "credits",
      },
    }),
  ).toBe(false);

  const claudeExhausted: Subscription = {
    profileId: "claude",
    profileName: "Claude Code",
    provider: "anthropic",
    planType: "max",
    status: "available",
    observedAt: null,
    error: null,
    windows: [
      {
        id: "anthropic.seven_day",
        label: "7-day",
        usedPercent: 100,
        windowDurationMins: 10080,
        resetsAt: null,
      },
    ],
    credits: {
      hasCredits: true,
      unlimited: false,
      used: 150,
      limit: 200,
      balance: 50,
      unit: "usd",
    },
  };
  expect(isUsingCredits(claudeExhausted)).toBe(true);
  expect(creditRemainingPercent(claudeExhausted.credits)).toBe(25);
});
