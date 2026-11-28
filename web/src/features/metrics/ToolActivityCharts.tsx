import { MetricsSkeleton } from "./MetricsSkeleton";
import { useId, useState } from "react";
import type { CSSProperties, KeyboardEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import { metricsApi } from "./api";
import type { MetricsRange, ToolActivity, ToolOutcomeCounts } from "./api";
import { MetricChart } from "./MetricChart";
import { compact, number, percent } from "./format";

const outcomes = [
  { key: "succeeded", label: "Succeeded", color: "var(--chart-2)" },
  { key: "failed", label: "Failed", color: "var(--chart-5)" },
  { key: "blocked", label: "Blocked", color: "var(--chart-3)" },
  { key: "running", label: "Running", color: "var(--chart-1)" },
] as const;
const empty: ToolOutcomeCounts = {
  succeeded: 0,
  failed: 0,
  blocked: 0,
  running: 0,
};
const total = (v: ToolOutcomeCounts) =>
  v.succeeded + v.failed + v.blocked + v.running;
const offset = () => {
  const minutes = -new Date().getTimezoneOffset();
  return `${minutes < 0 ? "-" : "+"}${String(Math.floor(Math.abs(minutes) / 60)).padStart(2, "0")}:${String(Math.abs(minutes) % 60).padStart(2, "0")}`;
};

function ActivityHeatmap({ data, zone }: { data: ToolActivity; zone: string }) {
  const dates = [...new Set(data.timeline.map((b) => b.bucket.slice(0, 10)))];
  const lookup = new Map(data.hours.map((h) => [`${h.date}/${h.hour}`, h]));
  const first = data.firstRecordedAt ? Date.parse(data.firstRecordedAt) : null;
  const until = Date.parse(data.until);
  const firstBucket = data.timeline[0]?.bucket;
  const windowStart = firstBucket
    ? Date.parse(
        `${firstBucket}${firstBucket.includes("T") ? ":00" : "T00:00:00"}${zone}`,
      )
    : until;
  const cells = dates.flatMap((date) =>
    Array.from({ length: 24 }, (_, hour) => {
      const start = Date.parse(
        `${date}T${String(hour).padStart(2, "0")}:00:00${zone}`,
      );
      const available =
        first !== null &&
        start >= windowStart &&
        start <= until &&
        start + 3_600_000 > first;
      return {
        date,
        hour,
        counts: available ? (lookup.get(`${date}/${hour}`) ?? empty) : null,
      };
    }),
  );
  const max = Math.max(
    1,
    ...cells.map((c) => (c.counts ? total(c.counts) : 0)),
  );
  const [tooltip] = useState(() => Tooltip.createHandle<number>());
  const tooltipId = useId();
  const [focused, setFocused] = useState(0);
  const describe = (i: number) => {
    const c = cells[i];
    if (!c) return "";
    const label = `${c.date} ${String(c.hour).padStart(2, "0")}:00`;
    return c.counts
      ? `${label} · ${number(total(c.counts))} recorded calls · ${outcomes.map((o) => `${number(c.counts![o.key])} ${o.label.toLowerCase()}`).join(" · ")}`
      : `${label} · No coverage: outside the recorded time window.`;
  };
  const move = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (event.key === "Escape") {
      event.preventDefault();
      tooltip.close();
      return;
    }
    const steps: Record<string, number> = {
      ArrowLeft: -1,
      ArrowRight: 1,
      ArrowUp: -24,
      ArrowDown: 24,
    };
    const step = steps[event.key];
    if (step === undefined) return;
    event.preventDefault();
    const next = Math.max(0, Math.min(cells.length - 1, index + step));
    const grid = event.currentTarget.closest('[role="grid"]');
    (
      grid?.querySelector(
        `[data-hour-index="${next}"]`,
      ) as HTMLButtonElement | null
    )?.focus();
    setFocused(next);
  };
  return (
    <section aria-label="Tool call activity heatmap">
      <div className="mt-5 mb-3 flex flex-wrap items-baseline justify-between gap-2">
        <h4 className="m-0">Activity by day and hour</h4>
      </div>
      <div
        role="grid"
        aria-label="Recorded tool calls by date and hour"
        aria-rowcount={dates.length + 1}
        aria-colcount={25}
        className="tool-heatmap-grid"
      >
        <div role="row" className="tool-heatmap-row tool-heatmap-hours">
          <span role="columnheader">Date</span>
          {Array.from({ length: 24 }, (_, hour) => (
            <span role="columnheader" key={hour} aria-label={`${hour}:00`}>
              {hour % 6 === 0 || hour === 23
                ? String(hour).padStart(2, "0")
                : ""}
            </span>
          ))}
        </div>
        {dates.map((date, row) => (
          <div role="row" key={date} className="tool-heatmap-row">
            <span role="rowheader" className="tool-heatmap-date" title={date}>
              {date.slice(5)}
            </span>
            {cells.slice(row * 24, (row + 1) * 24).map((cell, hour) => {
              const index = row * 24 + hour;
              const count = cell.counts ? total(cell.counts) : null;
              const intensity = count
                ? 20 + (80 * Math.log1p(count)) / Math.log1p(max)
                : 0;
              return (
                <TooltipTrigger
                  key={hour}
                  id={`${tooltipId}-${index}`}
                  handle={tooltip}
                  payload={index}
                  delay={0}
                  closeDelay={100}
                  closeOnClick={false}
                  render={
                    <button
                      type="button"
                      role="gridcell"
                      key={hour}
                      data-hour-index={index}
                      data-date={date}
                      data-hour={hour}
                      data-count={count ?? "unavailable"}
                      data-unavailable={count === null ? "" : undefined}
                      tabIndex={index === focused ? 0 : -1}
                      aria-label={describe(index)}
                      data-heat={count ? "" : undefined}
                      style={
                        count
                          ? ({ "--heat": `${intensity}%` } as CSSProperties)
                          : undefined
                      }
                      onFocus={() => {
                        setFocused(index);
                      }}
                      onClick={(event) => tooltip.open(event.currentTarget.id)}
                      onKeyDown={(event) => move(event, index)}
                    />
                  }
                />
              );
            })}
          </div>
        ))}
      </div>
      <Tooltip handle={tooltip} disableHoverablePopup>
        {({ payload }) => {
          const cell = payload == null ? undefined : cells[payload];
          return (
            <TooltipContent variant="surface" side="top" sideOffset={6}>
              <div className="flex min-w-[154px] flex-col items-stretch gap-2 tabular-nums">
                {cell && (
                  <>
                    <b>
                      {cell.date} · {String(cell.hour).padStart(2, "0")}:00
                    </b>
                    {cell.counts ? (
                      <>
                        <span>{number(total(cell.counts))} recorded calls</span>
                        <div className="grid gap-1">
                          {outcomes.map((o) => (
                            <span
                              key={o.key}
                              className="flex items-center gap-2"
                            >
                              {o.label}
                              <b className="ml-auto pl-5">
                                {number(cell.counts![o.key])}
                              </b>
                            </span>
                          ))}
                        </div>
                      </>
                    ) : (
                      <span>No coverage</span>
                    )}
                  </>
                )}
              </div>
            </TooltipContent>
          );
        }}
      </Tooltip>
      <div className="tool-heatmap-key metrics-muted">
        <span>
          <i className="tool-heatmap-unavailable" />
          No coverage
        </span>
        <span>
          <i />0 calls
        </span>
        <span>Less</span>
        {[25, 50, 75, 100].map((value) => (
          <i
            key={value}
            className="tool-heat"
            style={{ "--heat": `${value}%` } as CSSProperties}
          />
        ))}
        <span>More</span>
      </div>
    </section>
  );
}

export function ToolActivityCharts({
  data,
  range,
  active,
}: {
  data?: ToolActivity;
  range: MetricsRange;
  active: boolean;
}) {
  const [tool, setTool] = useState("");
  const toolOptions = [
    { value: "", label: "All tools" },
    ...[...new Set([...(data?.tools ?? []), ...(tool ? [tool] : [])])]
      .sort()
      .map((name) => ({ value: name, label: name })),
  ];
  const filtered = useQuery({
    queryKey: ["metrics", "tool-activity", range, tool],
    queryFn: ({ signal }) => metricsApi.overview(range, signal, tool),
    enabled: active && !!tool,
    staleTime: 30_000,
  });
  const activity = tool ? filtered.data?.toolActivity : data;
  const zone = offset();
  const totals =
    activity?.timeline.reduce(
      (sum, bucket) => ({
        succeeded: sum.succeeded + bucket.succeeded,
        failed: sum.failed + bucket.failed,
        blocked: sum.blocked + bucket.blocked,
        running: sum.running + bucket.running,
      }),
      { ...empty },
    ) ?? empty;
  const calls = total(totals);
  const completed = calls - totals.running;
  const first = activity?.firstRecordedAt
    ? Date.parse(activity.firstRecordedAt)
    : null;
  const isHour = range === "24h";
  return (
    <section className="min-w-0" aria-label="Tool call activity">
      <div className="metrics-toolbar">
        <h3>Tool call activity</h3>
        <div className="flex items-center gap-2 text-sm text-muted-foreground max-sm:w-full max-sm:justify-between">
          <span>Tool</span>
          <Select
            items={toolOptions}
            value={tool}
            onValueChange={(value) => setTool(value ?? "")}
          >
            <SelectTrigger
              size="sm"
              variant="secondary"
              className="w-[200px] max-w-full"
              aria-label="Filter tool activity"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="start" alignItemWithTrigger={false}>
              <SelectGroup>
                {toolOptions.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
      </div>
      <p className="metrics-muted mt-2 mb-5">
        Recorded execution outcomes, grouped by call start time. Local time ·
        UTC{zone}. These are execution results, not quality estimates.
      </p>
      {tool && filtered.isPending ? (
        <MetricsSkeleton view="tools" label="Loading tool activity…" />
      ) : tool && filtered.isError ? (
        <div role="alert">
          <p>Could not load tool activity.</p>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void filtered.refetch()}
          >
            Retry
          </Button>
        </div>
      ) : !activity ? (
        <p className="metrics-muted">Tool activity is unavailable.</p>
      ) : (
        <>
          <div
            className="mt-5 mb-6 grid grid-cols-4 gap-4 max-sm:grid-cols-2"
            aria-label="Tool execution totals"
          >
            <div className="flex min-w-0 flex-col gap-1">
              <strong className="text-2xl font-semibold tabular-nums">
                {compact(calls)}
              </strong>
              <span className="text-xs text-muted-foreground">
                Recorded calls
              </span>
            </div>
            <div className="flex min-w-0 flex-col gap-1">
              <strong className="text-2xl font-semibold tabular-nums">
                {percent(completed ? totals.succeeded / completed : null)}
              </strong>
              <span className="text-xs text-muted-foreground">
                Success rate · finished calls
              </span>
            </div>
            <div className="flex min-w-0 flex-col gap-1">
              <strong className="text-2xl font-semibold tabular-nums">
                {number(totals.failed)}
              </strong>
              <span className="text-xs text-muted-foreground">Failed</span>
            </div>
            <div className="flex min-w-0 flex-col gap-1">
              <strong className="text-2xl font-semibold tabular-nums">
                {number(totals.blocked)}
              </strong>
              <span className="text-xs text-muted-foreground">Blocked</span>
            </div>
          </div>
          {!calls && (
            <p className="metrics-muted" role="status">
              No recorded tool calls in this range{tool ? ` for ${tool}` : ""}.
            </p>
          )}
          <h4>Calls over time</h4>
          <MetricChart
            label="Tool call outcomes over time"
            labels={activity.timeline.map((b) =>
              isHour
                ? `${b.bucket.slice(5, 10)} ${b.bucket.slice(11, 16)}`
                : b.bucket.slice(5, 10),
            )}
            series={outcomes.map((o) => ({
              name: o.label,
              color: o.color,
              values: activity.timeline.map((b) => {
                const start = Date.parse(
                  `${b.bucket}${isHour ? ":00" : "T00:00:00"}${zone}`,
                );
                return first === null ||
                  start + (isHour ? 3_600_000 : 86_400_000) <= first
                  ? null
                  : b[o.key];
              }),
            }))}
            height={220}
          />
          <ActivityHeatmap
            key={`${range}/${tool}`}
            data={activity}
            zone={zone}
          />
        </>
      )}
    </section>
  );
}
