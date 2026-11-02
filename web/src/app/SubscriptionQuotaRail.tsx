import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ProviderLogo } from "@/components/ProviderLogo";
import { Button } from "@/components/ui/button";
import { CircularProgress } from "@/components/ui/circular-progress";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { settingsApi, settingsKeys } from "@/features/settings/api";
import { canSignIn } from "@/features/settings/subscriptionSignIn";
import {
  subscriptionQuota,
  quotaWindowLabel,
} from "@/features/settings/subscriptionQuota";

import { QuotaResetTime } from "@/features/settings/QuotaResetTime";

export function SubscriptionQuotaRail() {
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    staleTime: 60_000,
    refetchInterval: 60_000,
  });
  const subscriptions = profiles.data?.filter(canSignIn) ?? [];
  const usage = useQuery({
    queryKey: settingsKeys.usage,
    queryFn: ({ signal }) => settingsApi.usage(signal),
    enabled: subscriptions.length > 0,
    staleTime: 60_000,
    refetchInterval: 60_000,
  });
  return subscriptions.map((profile) => {
    const subscription = usage.data?.find(
      (item) => item.profileId === profile.id,
    );
    const remaining = subscriptionQuota(subscription);
    const stale = usage.isError || subscription?.status === "stale";
    const summary =
      remaining === null
        ? usage.isPending
          ? "Loading quota…"
          : "Quota unavailable"
        : `${remaining.toFixed(0)}% remaining${stale ? " · Out of date" : ""}`;
    return (
      <Tooltip key={profile.id}>
        <TooltipTrigger
          render={
            <Button
              nativeButton={false}
              variant="ghost"
              size="icon-lg"
              render={<Link to="/settings?section=providers" />}
              aria-label={`${profile.name}: ${summary}`}
            />
          }
        >
          <CircularProgress
            value={remaining}
            tone={remaining !== null && remaining < 15 ? "danger" : "default"}
            aria-label={`${profile.name} quota remaining`}
          >
            <ProviderLogo kind={profile.provider_kind} />
          </CircularProgress>
        </TooltipTrigger>
        <TooltipContent
          side="right"
          sideOffset={8}
          variant="surface"
          density="comfortable"
        >
          <div className="flex w-64 max-w-full flex-col gap-3">
            <span className="text-sm font-medium">{profile.name}</span>
            {remaining === null ? (
              <span className="text-muted-foreground">{summary}</span>
            ) : (
              <div className="flex flex-col gap-3">
                {stale && (
                  <span className="text-muted-foreground">Out of date</span>
                )}
                {subscription?.windows.map((window) => (
                  <div key={window.id} className="flex flex-col gap-1">
                    <div className="flex items-baseline justify-between gap-4">
                      <span>{quotaWindowLabel(window.label)}</span>
                      <span className="shrink-0 tabular-nums">
                        {Math.max(
                          0,
                          Math.min(100, 100 - window.usedPercent),
                        ).toFixed(0)}
                        %
                        <span className="text-muted-foreground">
                          {" "}
                          remaining
                        </span>
                      </span>
                    </div>
                    {window.resetsAt && (
                      <QuotaResetTime resetsAt={window.resetsAt} />
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        </TooltipContent>
      </Tooltip>
    );
  });
}
