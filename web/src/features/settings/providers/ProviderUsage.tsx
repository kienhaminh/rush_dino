import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import type { Subscription } from "../api";
import { quotaWindowLabel } from "./subscriptionQuota";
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
  const single = windows.length === 1;
  return (
    <section
      className="settings-provider-usage"
      aria-label={`Usage for ${profileName}`}
    >
      <div className="settings-provider-usage-heading">
        <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
          <span>
            {single ? quotaWindowLabel(windows[0]!.label) : "Usage limits"}
          </span>
          {subscription?.planType && (
            <span className="text-muted-foreground">
              Plan: {subscription.planType}
            </span>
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
        <div className="settings-provider-usage-windows">
          {windows.map((window) => {
            const remaining = remainingPercent(window);
            return (
              <div className="settings-provider-usage-window" key={window.id}>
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
      <strong>{percent(remainingPercent(window))}%</strong>{" "}
      <span className="text-muted-foreground">remaining</span>
    </span>
  );
}
