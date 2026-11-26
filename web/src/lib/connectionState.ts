import { useState } from "react";

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);

export function isLoopbackHost(hostname?: string): boolean {
  const host = (
    hostname ?? (typeof window !== "undefined" ? window.location.hostname : "")
  )
    .trim()
    .toLowerCase();
  return LOOPBACK_HOSTS.has(host) || host.endsWith(".localhost");
}

type FailureTracker = {
  failures: number;
  lastErrorCount: number;
  lastDataUpdatedAt: number;
};

/**
 * Requires `threshold` consecutive query failures before reporting offline when
 * cached data already exists, avoiding transient flicker during quick restarts
 * or momentary blips. Initial loads with no cached data fail as soon as the
 * active fetch settles.
 */
export function useSustainedOffline({
  isError,
  isFetching,
  hasData,
  errorUpdateCount,
  dataUpdatedAt,
  threshold = 2,
}: {
  isError: boolean;
  isFetching: boolean;
  hasData: boolean;
  errorUpdateCount: number;
  dataUpdatedAt: number;
  threshold?: number;
}): boolean {
  const [tracker, setTracker] = useState<FailureTracker>(() => ({
    failures: isError && errorUpdateCount > 0 ? 1 : 0,
    lastErrorCount: errorUpdateCount,
    lastDataUpdatedAt: dataUpdatedAt,
  }));

  let next = tracker;
  if (!isError || dataUpdatedAt > tracker.lastDataUpdatedAt) {
    if (
      tracker.failures !== 0 ||
      tracker.lastErrorCount !== errorUpdateCount ||
      tracker.lastDataUpdatedAt !== dataUpdatedAt
    ) {
      next = {
        failures: 0,
        lastErrorCount: errorUpdateCount,
        lastDataUpdatedAt: dataUpdatedAt,
      };
    }
  } else if (errorUpdateCount > tracker.lastErrorCount) {
    next = {
      failures: tracker.failures + (errorUpdateCount - tracker.lastErrorCount),
      lastErrorCount: errorUpdateCount,
      lastDataUpdatedAt: dataUpdatedAt,
    };
  }
  if (next !== tracker) {
    setTracker(next);
  }

  if (!isError) return false;
  if (!hasData) return !isFetching;
  return next.failures >= threshold;
}
