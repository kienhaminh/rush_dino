import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { request } from "../../lib/http";

type HostMetrics = {
  cpuUsagePercent: number | null;
  memoryUsedBytes: number | null;
  memoryTotalBytes: number | null;
  swapUsedBytes: number | null;
  swapTotalBytes: number | null;
  uptimeSecs: number | null;
  sampledAt: string;
};

function memoryLabel(used: number | null, total: number | null) {
  if (used == null || total == null) return "Unavailable";
  return `${(used / 1024 ** 3).toFixed(1)} / ${(total / 1024 ** 3).toFixed(1)} GiB`;
}

function percentage(used: number | null, total: number | null) {
  return used == null || total == null || total === 0
    ? 0
    : Math.min(100, Math.max(0, (used / total) * 100));
}

function uptimeLabel(seconds: number) {
  const days = Math.floor(seconds / 86400);
  const hours = Math.floor((seconds % 86400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return `${days ? `${days}d ` : ""}${hours}h ${minutes}m`;
}

export function HostActivity({ open }: { open: boolean }) {
  const metrics = useQuery({
    queryKey: ["system", "host-metrics"],
    queryFn: ({ signal }) =>
      request<HostMetrics>("/api/system/host-metrics", { signal }),
    enabled: open,
    refetchInterval: open ? 2000 : false,
    refetchIntervalInBackground: false,
    staleTime: 1000,
    retry: 1,
  });
  const data = metrics.data;
  return (
    <section aria-label="Activity Monitor" className="flex flex-col gap-2">
      <div className="flex items-center justify-between gap-2">
        <div className="text-[13px] font-semibold text-muted-foreground">
          Activity Monitor
        </div>
        <span className="text-xs text-muted-foreground">
          {metrics.isError ? "Offline" : data ? "Live · 2s" : "Loading…"}
        </span>
      </div>
      {!data && !metrics.isError && (
        <p role="status" className="text-xs text-muted-foreground">
          Measuring host activity…
        </p>
      )}
      {data && (
        <>
          <div className="flex flex-col gap-1.5">
            <div className="flex justify-between gap-2 text-xs">
              <span>CPU</span>
              <b className="tabular-nums">
                {data.cpuUsagePercent == null
                  ? "Unavailable"
                  : `${data.cpuUsagePercent.toFixed(1)}%`}
              </b>
            </div>
            {data.cpuUsagePercent != null && (
              <Progress aria-label="CPU usage" value={data.cpuUsagePercent} />
            )}
          </div>
          <div className="flex flex-col gap-1.5">
            <div className="flex justify-between gap-2 text-xs">
              <span>Memory</span>
              <b className="tabular-nums">
                {memoryLabel(data.memoryUsedBytes, data.memoryTotalBytes)}
              </b>
            </div>
            {data.memoryUsedBytes != null && data.memoryTotalBytes != null && (
              <Progress
                aria-label="Memory usage"
                value={percentage(data.memoryUsedBytes, data.memoryTotalBytes)}
              />
            )}
          </div>
          <div className="flex flex-col gap-1.5">
            <div className="flex justify-between gap-2 text-xs">
              <span>Swap</span>
              <b className="tabular-nums">
                {memoryLabel(data.swapUsedBytes, data.swapTotalBytes)}
              </b>
            </div>
            {data.swapUsedBytes != null && data.swapTotalBytes != null && (
              <Progress
                aria-label="Swap usage"
                value={percentage(data.swapUsedBytes, data.swapTotalBytes)}
              />
            )}
          </div>
          <div className="flex justify-between gap-2 text-xs text-muted-foreground">
            <span>Host uptime</span>
            <span className="tabular-nums">
              {data.uptimeSecs == null
                ? "Unavailable"
                : uptimeLabel(data.uptimeSecs)}
            </span>
          </div>
          <p className="text-xs text-muted-foreground">
            Server host · Last sample{" "}
            {new Date(data.sampledAt).toLocaleTimeString()}
          </p>
        </>
      )}
      {metrics.isError && (
        <div role="alert" className="flex flex-col items-start gap-1">
          <p className="text-xs text-muted-foreground">
            {data ? "Showing the last sample. " : ""}Host metrics unavailable.
          </p>
          <Button variant="ghost" size="xs" onClick={() => metrics.refetch()}>
            Retry
          </Button>
        </div>
      )}
    </section>
  );
}
