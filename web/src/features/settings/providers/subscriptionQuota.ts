import type { Subscription } from "../api";
import type { SubscriptionCredits } from "@/lib/subscription";

const usdFormatter = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: "USD",
  maximumFractionDigits: 2,
});

const creditNumberFormatter = new Intl.NumberFormat("en-US", {
  maximumFractionDigits: 2,
});

export function formatSubscriptionCredits(
  credits?: SubscriptionCredits | null,
): { label: string; value: string } | null {
  if (!credits) return null;
  if (credits.unlimited) {
    return { label: "Credits", value: "Unlimited" };
  }
  if (credits.unit === "usd") {
    const usedOk =
      typeof credits.used === "number" && Number.isFinite(credits.used);
    const limitOk =
      typeof credits.limit === "number" && Number.isFinite(credits.limit);
    const balanceOk =
      typeof credits.balance === "number" && Number.isFinite(credits.balance);
    if (usedOk && limitOk) {
      return {
        label: "Extra usage",
        value: `${usdFormatter.format(credits.used!)} / ${usdFormatter.format(credits.limit!)}`,
      };
    }
    if (balanceOk) {
      return { label: "Credits", value: usdFormatter.format(credits.balance!) };
    }
    if (usedOk) {
      return {
        label: "Extra usage",
        value: `${usdFormatter.format(credits.used!)} used`,
      };
    }
    return null;
  }
  if (typeof credits.balance === "number" && Number.isFinite(credits.balance)) {
    return {
      label: "Credits",
      value: `${creditNumberFormatter.format(credits.balance)} credits`,
    };
  }
  if (credits.hasCredits) {
    return { label: "Credits", value: "Available" };
  }
  return null;
}

export function hasAvailableCredits(
  credits?: SubscriptionCredits | null,
): boolean {
  if (!credits) return false;
  if (credits.unlimited) return true;
  if (typeof credits.balance === "number" && Number.isFinite(credits.balance)) {
    return credits.balance > 0;
  }
  return credits.hasCredits;
}

export function creditRemainingPercent(
  credits?: SubscriptionCredits | null,
): number | null {
  if (
    !credits ||
    typeof credits.limit !== "number" ||
    !Number.isFinite(credits.limit) ||
    credits.limit <= 0 ||
    typeof credits.balance !== "number" ||
    !Number.isFinite(credits.balance) ||
    credits.balance < 0
  ) {
    return null;
  }
  return Math.max(0, Math.min(100, (credits.balance / credits.limit) * 100));
}

export function isUsingCredits(subscription?: Subscription): boolean {
  if (
    !subscription ||
    !["available", "stale"].includes(subscription.status) ||
    !hasAvailableCredits(subscription.credits)
  ) {
    return false;
  }
  const weekly = subscription.windows.find(
    (window) =>
      window.id === "anthropic.seven_day" ||
      window.id === "codex.secondary" ||
      window.windowDurationMins === 10080,
  );
  return Boolean(
    weekly && Number.isFinite(weekly.usedPercent) && weekly.usedPercent >= 100,
  );
}

/** A subscription is constrained by its most exhausted quota window. */
export function subscriptionQuota(subscription?: Subscription): number | null {
  if (
    !subscription ||
    !["available", "stale"].includes(subscription.status) ||
    !subscription.windows.length
  )
    return null;
  if (
    subscription.windows.some((window) => !Number.isFinite(window.usedPercent))
  )
    return null;
  return Math.max(
    0,
    Math.min(
      100,
      ...subscription.windows.map((window) => 100 - window.usedPercent),
    ),
  );
}

export function quotaWindowLabel(label: string): string {
  if (label === "5-hour") return "Current session";
  if (label === "7-day") return "Weekly";
  return label === "Codex 7-day" ? "Weekly usage" : label;
}
