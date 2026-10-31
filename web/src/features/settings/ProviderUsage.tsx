import { RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Skeleton } from "@/components/ui/skeleton";
import type { Subscription } from "./api";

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
  // One window needs no label of its own: its share left sits beside Plan.
  const single = windows.length === 1;
  return (
    <section
      className="settings-provider-usage"
      aria-label={`Usage for ${profileName}`}
    >
      <div className="settings-provider-usage-heading">
        <span>
          Plan
          {subscription?.planType && (
            <span className="ml-2 text-muted-foreground">
              {subscription.planType}
            </span>
          )}
        </span>
        <div className="flex items-center gap-2">
          {!pending && single && <Remaining window={windows[0]!} />}
          {!pending && status && (
            <span className="text-muted-foreground">{status}</span>
          )}
          <Button
            size="icon-xs"
            variant="ghost"
            disabled={refreshing}
            aria-label={`Refresh usage for ${profileName}`}
            onClick={onRefresh}
          >
            <RefreshCw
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
              <div
                className="settings-provider-usage-window"
                key={window.id}
                data-low={remaining <= 10 || undefined}
              >
                {!single && (
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <span>{window.label}</span>
                    <Remaining window={window} />
                  </div>
                )}
                <Progress
                  value={remaining}
                  aria-label={`${profileName} ${window.label} remaining`}
                />
                {window.resetsAt && (
                  <span className="text-muted-foreground">
                    Resets {new Date(window.resetsAt).toLocaleString()}
                  </span>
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
