import { useQueries, useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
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
import { canSignIn } from "@/features/settings/providers/subscriptionSignIn";
import {
  creditRemainingPercent,
  formatSubscriptionCredits,
  isUsingCredits,
  subscriptionQuota,
  quotaWindowLabel,
} from "@/features/settings/providers/subscriptionQuota";

import { QuotaResetTime } from "@/features/settings/providers/QuotaResetTime";
import type { Subscription } from "@/features/settings/api";

function splitQuota(subscription?: Subscription) {
  if (!subscription || !["available", "stale"].includes(subscription.status))
    return null;
  const base = subscription.windows.filter((window) =>
    [
      "anthropic.five_hour",
      "anthropic.seven_day",
      "codex.primary",
      "codex.secondary",
    ].includes(window.id),
  );
  const five = base.find(
    (window) =>
      window.id === "anthropic.five_hour" ||
      (window.id.startsWith("codex.") && window.windowDurationMins === 300),
  );
  const weekly = base.find(
    (window) =>
      window.id === "anthropic.seven_day" ||
      (window.id.startsWith("codex.") && window.windowDurationMins === 10080),
  );
  if (
    !five ||
    !weekly ||
    !Number.isFinite(five.usedPercent) ||
    !Number.isFinite(weekly.usedPercent)
  )
    return null;
  return [five, weekly].map((window) =>
    Math.max(0, Math.min(100, 100 - window.usedPercent)),
  ) as [number, number];
}

function SplitQuotaRing({
  name,
  values,
  children,
}: {
  name: string;
  values: [number, number];
  children: ReactNode;
}) {
  const paths = [
    "M14 2.14 A14 14 0 0 0 14 29.86",
    "M18 2.14 A14 14 0 0 1 18 29.86",
  ];
  return (
    <span className="relative inline-flex size-[32px] shrink-0 items-center justify-center">
      <svg
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 size-[32px]"
        viewBox="0 0 32 32"
        fill="none"
      >
        {paths.map((path, index) => (
          <g key={path}>
            <path
              d={path}
              stroke={
                values[index] === 0 ? "var(--destructive)" : "var(--input)"
              }
              strokeWidth="2.5"
              strokeLinecap="round"
            />
            {values[index]! > 0 && (
              <path
                d={path}
                pathLength="100"
                stroke={
                  values[index]! < 15 ? "var(--destructive)" : "var(--signal)"
                }
                strokeWidth="2.5"
                strokeLinecap="round"
                strokeDasharray={`${values[index]} 100`}
              />
            )}
          </g>
        ))}
      </svg>
      {values.map((value, index) => (
        <span
          key={index}
          className="sr-only"
          role="progressbar"
          aria-label={`${name} ${index === 0 ? "Current session" : "Weekly"} remaining`}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={value}
        />
      ))}
      <span className="relative flex size-[16px] items-center justify-center [&>img]:size-[16px] [&>svg]:size-[16px]">
        {children}
      </span>
    </span>
  );
}

export function SubscriptionQuotaRail() {
  const profiles = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    staleTime: 60_000,
    refetchInterval: 60_000,
  });
  const subscriptions = profiles.data?.filter(canSignIn) ?? [];
  const connections = useQueries({
    queries: subscriptions.map((profile) => ({
      queryKey: settingsKeys.connection(profile.id),
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        settingsApi.connection(profile.id, signal),
      staleTime: 0,
      refetchInterval: 60_000,
      retry: false,
    })),
  });
  const usage = useQuery({
    queryKey: settingsKeys.usage,
    queryFn: ({ signal }) => settingsApi.usage(signal),
    enabled: subscriptions.length > 0,
    staleTime: 60_000,
    refetchInterval: 60_000,
  });
  const connectedSubscriptions = subscriptions.filter(
    (profile, index) =>
      connections[index]?.data?.connected === true ||
      (!usage.isError &&
        usage.data?.some(
          (item) =>
            item.profileId === profile.id && item.status === "available",
        )),
  );
  return connectedSubscriptions.map((profile) => {
    const subscription = usage.data?.find(
      (item) => item.profileId === profile.id,
    );
    const remaining = subscriptionQuota(subscription);
    const split = splitQuota(subscription);
    const creditSummary = formatSubscriptionCredits(subscription?.credits);
    const usingCredits = isUsingCredits(subscription);
    const creditPct = creditRemainingPercent(subscription?.credits);
    const stale = usage.isError || subscription?.status === "stale";
    const baseSummary = usingCredits
      ? `Using credits${creditSummary ? ` · ${creditSummary.label}: ${creditSummary.value}` : ""} · Weekly 0% remaining`
      : split
        ? `Current session ${split[0].toFixed(0)}% remaining · Weekly ${split[1].toFixed(0)}% remaining`
        : remaining === null
          ? creditSummary
            ? `${creditSummary.label}: ${creditSummary.value}`
            : usage.isPending
              ? "Loading quota…"
              : "Quota unavailable"
          : `${remaining.toFixed(0)}% remaining`;
    const summary = usingCredits
      ? `${baseSummary}${stale ? " · Out of date" : ""}`
      : remaining !== null && creditSummary
        ? `${baseSummary} · ${creditSummary.label}: ${creditSummary.value}${stale ? " · Out of date" : ""}`
        : remaining !== null || creditSummary
          ? `${baseSummary}${stale ? " · Out of date" : ""}`
          : baseSummary;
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
          {usingCredits ? (
            <CircularProgress
              value={creditPct ?? 100}
              tone="attention"
              aria-label={`${profile.name} using credits`}
            >
              <ProviderLogo kind={profile.provider_kind} />
            </CircularProgress>
          ) : split ? (
            <SplitQuotaRing name={profile.name} values={split}>
              <ProviderLogo kind={profile.provider_kind} />
            </SplitQuotaRing>
          ) : (
            <CircularProgress
              value={remaining}
              tone={remaining !== null && remaining < 15 ? "danger" : "default"}
              aria-label={`${profile.name} quota remaining`}
            >
              <ProviderLogo kind={profile.provider_kind} />
            </CircularProgress>
          )}
        </TooltipTrigger>
        <TooltipContent
          side="right"
          sideOffset={8}
          variant="surface"
          density="comfortable"
        >
          <div className="flex w-64 max-w-full flex-col gap-3">
            <span className="text-sm font-medium">{profile.name}</span>
            {remaining === null && !creditSummary ? (
              <span className="text-muted-foreground">{summary}</span>
            ) : (
              <div className="flex flex-col gap-3">
                {usingCredits ? (
                  <span className="font-medium text-attention">
                    Using credits
                  </span>
                ) : (
                  split && (
                    <span className="text-muted-foreground">
                      Left: Current session · Right: Weekly
                    </span>
                  )
                )}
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
                {creditSummary && (
                  <div
                    className={
                      subscription?.windows.length
                        ? "flex items-baseline justify-between gap-4 border-t border-hair pt-2.5"
                        : "flex items-baseline justify-between gap-4"
                    }
                  >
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
                          ? "shrink-0 font-medium text-attention tabular-nums"
                          : "shrink-0 tabular-nums"
                      }
                    >
                      {creditSummary.value}
                    </span>
                  </div>
                )}
              </div>
            )}
          </div>
        </TooltipContent>
      </Tooltip>
    );
  });
}
