import type { Subscription } from "../api";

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
