import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import type { Subscription } from "../api";
import {
  creditRemainingPercent,
  formatSubscriptionCredits,
  isUsingCredits,
  quotaWindowLabel,
} from "./subscriptionQuota";
import { QuotaResetTime } from "./QuotaResetTime";

const percent = (value: number) =>
  new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }).format(value);

export function ProviderUsage({
  profileName,
  subscription,
  pending,
  error,
  refreshing,
  onRefresh,
}: {
  profileName: string;
  subscription?: Subscription;
  pending: boolean;
  error: boolean;
  refreshing: boolean;
  onRefresh: () => void;
}) {
  // Usage shows once the provider has answered; a provider that is signed
  // out or cannot be read shows nothing rather than an empty "Unavailable".
  const known =
    !error &&
    (subscription?.status === "available" || subscription?.status === "stale");
  if (!pending && !known) return null;
  const status = subscription?.status === "stale" ? "Out of date" : null;
  const windows = subscription?.windows ?? [];
  const creditSummary = formatSubscriptionCredits(subscription?.credits);
  const usingCredits = isUsingCredits(subscription);
  const creditPct = creditRemainingPercent(subscription?.credits);
  const single = windows.length === 1;
  return (
    <section
      className="mb-3 ml-8 text-xs tabular-nums max-sm:ml-0"
      aria-label={`Usage for ${profileName}`}
    >
      <div className="mb-2 flex flex-wrap items-center justify-between gap-2 font-medium">
        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
          <span>
            {single ? quotaWindowLabel(windows[0]!.label) : "Usage limits"}
          </span>
          {subscription?.planType && (
            <span className="text-muted-foreground">
              Plan: {subscription.planType}
            </span>
          )}
          {!pending && usingCredits && (
            <span className="text-attention">Using credits</span>
          )}
        </div>
        <div className="flex items-center gap-2">
          {!pending && single && <Remaining window={windows[0]!} />}
          {!pending && status && (
            <span className="text-muted-foreground">{status}</span>
          )}
          <Button
            size="icon-sm"
            variant="ghost"
            disabled={refreshing}
            aria-label={`Refresh usage for ${profileName}`}
            onClick={onRefresh}
          >
            <RefreshCw
              strokeWidth={1.5}
              className={
                refreshing
                  ? "animate-spin motion-reduce:animate-none"
                  : undefined
              }
            />
          </Button>
        </div>
      </div>
      {pending ? (
        <div
          className="space-y-2"
          role="status"
          aria-label="Loading subscription usage…"
        >
          <Skeleton className="h-3 w-32" />
          <Skeleton className="h-1.5 w-full" />
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-4 empty:hidden">
          {windows.map((window) => {
            const remaining = remainingPercent(window);
            return (
              <div className="flex flex-col gap-2" key={window.id}>
                {!single && (
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <span>{quotaWindowLabel(window.label)}</span>
                    <Remaining window={window} />
                  </div>
                )}
                <Progress
                  value={remaining}
                  tone={remaining < 15 ? "destructive" : "default"}
                  aria-label={`${profileName} ${quotaWindowLabel(window.label)} remaining`}
                />
                {window.resetsAt && (
                  <QuotaResetTime resetsAt={window.resetsAt} />
                )}
              </div>
            );
          })}
          {creditSummary && (
            <div className="flex flex-col gap-2 border-t border-hair pt-2.5">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <span
                  className={
                    usingCredits ? "font-medium text-attention" : undefined
                  }
                >
                  {creditSummary.label}
                </span>
                <span
                  className={
                    usingCredits
                      ? "font-medium text-attention tabular-nums"
                      : "font-medium tabular-nums"
                  }
                >
                  {creditSummary.value}
                </span>
              </div>
              {usingCredits && creditPct !== null && (
                <Progress
                  value={creditPct}
                  tone="attention"
                  aria-label={`${profileName} ${creditSummary.label} remaining`}
                />
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

type UsageWindow = Subscription["windows"][number];

function remainingPercent(window: UsageWindow): number {
  return Math.max(0, Math.min(100, 100 - window.usedPercent));
}

function Remaining({ window }: { window: UsageWindow }) {
  return (
    <span className="font-normal">
      <strong className="text-sm font-medium">
        {percent(remainingPercent(window))}%
      </strong>{" "}
      <span className="text-muted-foreground">remaining</span>
    </span>
  );
}
