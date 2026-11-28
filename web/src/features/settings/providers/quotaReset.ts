export function quotaReset(resetsAt: string, now: number): string | null {
  const remaining = Date.parse(resetsAt) - now;
  if (!Number.isFinite(remaining)) return null;
  if (remaining <= 0) return "Reset pending";
  const minutes = Math.floor(remaining / 60_000);
  if (minutes === 0) return "Resets in <1m";
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  if (days > 0) return `Resets in ${days}d${hours ? ` ${hours}h` : ""}`;
  const rest = minutes % 60;
  if (hours > 0) return `Resets in ${hours}h${rest ? ` ${rest}m` : ""}`;
  return `Resets in ${minutes}m`;
}
