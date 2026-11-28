import { useEffect, useState } from "react";
import { quotaReset } from "./quotaReset";

export function QuotaResetTime({ resetsAt }: { resetsAt: string }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const interval = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(interval);
  }, []);
  const label = quotaReset(resetsAt, now);
  if (!label) return null;
  return (
    <time
      dateTime={resetsAt}
      title={new Date(resetsAt).toLocaleString()}
      className="whitespace-nowrap text-muted-foreground tabular-nums"
    >
      {label}
    </time>
  );
}
