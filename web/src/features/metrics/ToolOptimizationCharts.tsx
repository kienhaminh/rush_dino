import { useState } from "react";
import {
  CartesianGrid,
  Scatter as RechartsScatter,
  ScatterChart,
  XAxis,
  YAxis,
  ZAxis,
  type ScatterShapeProps,
} from "recharts";
import { InfoIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from "@/components/ui/chart";
import { MetricChart } from "./MetricChart";
import { color, compact, duration, number, percent } from "./format";
import type { ToolOptimization, ToolOptimizationTool } from "./api";
import type { CSSProperties } from "react";

type Group = "all" | "errors" | "slow" | "rare";
const groups = [
  { value: "all", label: "All tools" },
  { value: "errors", label: "Error-prone · ≥20% failed" },
  { value: "slow", label: "Slow · p95 ≥10s" },
  { value: "rare", label: "Rarely used · ≤10 calls" },
];
const minimums = [1, 5, 20].map((value) => ({
  value,
  label: `Min. ${value} ${value === 1 ? "call" : "calls"}`,
}));
const flags = [
  { key: "irrelevant", label: "Unrelated tool", fill: color(3) },
  { key: "argumentMismatch", label: "Mismatched arguments", fill: color(5) },
  { key: "unhelpful", label: "Unhelpful result", fill: color(7) },
] as const;
const errorRate = (t: ToolOptimizationTool) =>
  t.failed + t.succeeded ? t.failed / (t.failed + t.succeeded) : null;
const describe = (t: ToolOptimizationTool) =>
  `${t.name} · ${number(t.calls)} calls · ${number(t.failed)} failed (${percent(errorRate(t))}) · p95 ${duration(t.p95DurationMs)} · Total ${duration(t.totalDurationMs)} · ${number(t.timedCalls)}/${number(t.calls)} timed`;
const toolEfficiencyChartConfig = {
  calls: { label: "Calls" },
  p95Seconds: { label: "p95 (seconds)" },
};

type ToolEfficiencyPoint = {
  name: string;
  tool: ToolOptimizationTool;
  calls: number;
  p95Seconds: number;
  totalDurationMs: number;
  fill: string;
};

const errorFill = (tool: ToolOptimizationTool) => {
  const rate = errorRate(tool);
  return rate == null
    ? "var(--muted-foreground)"
    : rate >= 0.2
      ? color(5)
      : rate >= 0.05
        ? color(3)
        : color(2);
};

function Scatter({
  tools,
  population,
  selected,
  onSelect,
}: {
  tools: ToolOptimizationTool[];
  population: ToolOptimizationTool[];
  selected: string | null;
  onSelect: (name: string) => void;
}) {
  const measured = tools.filter((t) => t.p95DurationMs != null);
  const maxCalls = Math.max(2, ...population.map((t) => t.calls)) * 1.4;
  const highest = Math.max(
    1,
    ...population.map((t) => (t.p95DurationMs ?? 0) / 1000),
  );
  const magnitude = 10 ** Math.floor(Math.log10(highest));
  const yMax = Math.ceil((highest * 1.1) / magnitude) * magnitude;
  const totalMax = Math.max(
    1,
    ...population.map((t) => t.totalDurationMs ?? 0),
  );
  const xTicks = Array.from(
    { length: Math.ceil(Math.log10(maxCalls)) + 1 },
    (_, power) => 10 ** power,
  )
    .flatMap((value) => [value, value * 5])
    .filter(
      (value, index, values) =>
        value <= maxCalls && values.indexOf(value) === index,
    );
  const points: ToolEfficiencyPoint[] = measured.map((tool) => ({
    name: tool.name,
    tool,
    calls: tool.calls,
    p95Seconds: tool.p95DurationMs! / 1000,
    totalDurationMs: tool.totalDurationMs ?? 0,
    fill: errorFill(tool),
  }));
  if (!measured.length) {
    return (
      <p className="grid min-h-[120px] place-items-center text-sm text-muted-foreground">
        {tools.length
          ? "Execution timing unavailable."
          : "No tools match these filters."}
      </p>
    );
  }
  return (
    <ChartContainer
      config={toolEfficiencyChartConfig}
      className="relative w-full aspect-auto"
      style={{ height: 270 }}
      role="group"
      aria-label="Tool execution efficiency"
    >
      <ScatterChart
        accessibilityLayer
        margin={{ top: 22, right: 12, bottom: 32, left: 8 }}
      >
        <CartesianGrid
          vertical={false}
          stroke="var(--border)"
          strokeDasharray="2 4"
        />
        <XAxis
          type="number"
          dataKey="calls"
          name="Calls"
          scale="log"
          domain={[1, maxCalls]}
          ticks={xTicks}
          tickFormatter={compact}
          tickLine={false}
          axisLine={false}
          tickMargin={8}
          height={40}
          label={{
            value: "Calls · log scale",
            position: "insideBottom",
            offset: -22,
          }}
        />
        <YAxis
          type="number"
          dataKey="p95Seconds"
          name="p95 (seconds)"
          domain={[0, yMax]}
          ticks={[0, yMax / 2, yMax]}
          tickFormatter={number}
          tickLine={false}
          axisLine={false}
          width={42}
          label={{
            value: "p95 (seconds)",
            angle: -90,
            position: "insideLeft",
          }}
        />
        <ZAxis
          type="number"
          dataKey="totalDurationMs"
          domain={[0, totalMax]}
          range={[0, Math.PI * 17 * 17]}
        />
        <ChartTooltip
          cursor={false}
          content={({ active, payload }) => {
            const entry = payload?.[0];
            const point = entry?.payload as ToolEfficiencyPoint | undefined;
            if (!active || !entry || !point) return null;
            return (
              <ChartTooltipContent
                active={active}
                payload={[entry]}
                label={point.name}
                labelFormatter={() => point.name}
                formatter={() => (
                  <dl className="grid w-full gap-1">
                    {[
                      ["Calls", number(point.tool.calls)],
                      [
                        "Failed",
                        `${number(point.tool.failed)} (${percent(errorRate(point.tool))})`,
                      ],
                      ["p95", duration(point.tool.p95DurationMs)],
                      ["Total time", duration(point.tool.totalDurationMs)],
                      [
                        "Timed calls",
                        `${number(point.tool.timedCalls)}/${number(point.tool.calls)}`,
                      ],
                    ].map(([name, value]) => (
                      <div key={name} className="flex justify-between gap-6">
                        <dt className="text-muted-foreground">{name}</dt>
                        <dd className="font-mono tabular-nums">{value}</dd>
                      </div>
                    ))}
                  </dl>
                )}
                hideIndicator
              />
            );
          }}
        />
        <RechartsScatter
          data={points}
          dataKey="p95Seconds"
          name="Tool"
          isAnimationActive={false}
          shape={(shapeProps: ScatterShapeProps) => {
            const point = shapeProps.payload as ToolEfficiencyPoint | undefined;
            if (!point || shapeProps.cx == null || shapeProps.cy == null)
              return null;
            const pressed = selected === point.name;
            return (
              <circle
                cx={shapeProps.cx}
                cy={shapeProps.cy}
                r={Math.max(3, Math.sqrt(shapeProps.size / Math.PI))}
                fill={point.fill}
                fillOpacity={0.8}
                stroke={pressed ? "var(--foreground)" : "transparent"}
                strokeWidth={2}
                className="cursor-pointer"
                role="button"
                tabIndex={0}
                aria-label={describe(point.tool)}
                aria-pressed={pressed}
                onClick={(event) => {
                  event.stopPropagation();
                  onSelect(point.name);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    onSelect(point.name);
                  }
                }}
              />
            );
          }}
        />
      </ScatterChart>
    </ChartContainer>
  );
}

export function ToolOptimizationCharts({
  data,
  buckets,
}: {
  data?: ToolOptimization;
  buckets: string[];
}) {
  const [group, setGroup] = useState<Group>("all");
  const [minimum, setMinimum] = useState(1);
  const [selected, setSelected] = useState<string | null>(null);
  const [hidden, setHidden] = useState<string[]>([]);
  const tools = (data?.tools ?? []).filter(
    (t) =>
      t.calls >= minimum &&
      (group === "all" ||
        (group === "errors" && (errorRate(t) ?? 0) >= 0.2) ||
        (group === "slow" &&
          t.p95DurationMs != null &&
          t.p95DurationMs >= 10_000) ||
        (group === "rare" && t.calls <= 10)),
  );
  const quality = buckets.map((bucket) => {
    const sum = {
      calls: 0,
      judged: 0,
      irrelevant: 0,
      argumentMismatch: 0,
      unhelpful: 0,
    };
    for (const t of tools) {
      const row = t.quality.find((v) => v.bucket === bucket);
      if (row)
        for (const key of Object.keys(sum) as (keyof typeof sum)[])
          sum[key] += row[key];
    }
    return sum;
  });
  const calls = tools.reduce((sum, t) => sum + t.calls, 0);
  const judged = quality.reduce((sum, q) => sum + q.judged, 0);
  const selection = tools.find((t) => t.name === selected);
  return (
    <section className="py-4" aria-label="Tool optimization">
      <div className="mb-7 flex flex-wrap items-center gap-3">
        <Select
          items={groups}
          value={group}
          onValueChange={(value) => {
            if (value != null) {
              setGroup(value as Group);
              setSelected(null);
            }
          }}
        >
          <SelectTrigger
            size="sm"
            variant="secondary"
            aria-label="Filter tool optimization"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {groups.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <Select
          items={minimums}
          value={minimum}
          onValueChange={(value) => {
            if (value != null) {
              setMinimum(value);
              setSelected(null);
            }
          }}
        >
          <SelectTrigger
            size="sm"
            variant="secondary"
            aria-label="Minimum tool calls"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {minimums.map((option) => (
                <SelectItem key={option.value} value={option.value}>
                  {option.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <span className="metrics-muted" role="status">
          {number(tools.length)}/{number(data?.tools.length ?? 0)} tools
        </span>
      </div>
      {!data ? (
        <p className="metrics-muted">Tool optimization unavailable.</p>
      ) : (
        <div className="grid grid-cols-2 gap-7 max-md:grid-cols-1">
          <section className="min-w-0" aria-label="Tool efficiency">
            <div className="mb-2 flex min-h-6 flex-wrap items-center gap-2">
              <h3 className="m-0">Execution efficiency</h3>
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label="About execution efficiency"
                    />
                  }
                >
                  <InfoIcon />
                </TooltipTrigger>
                <TooltipContent>
                  Bubble area: measured total execution time. Color: failed /
                  (succeeded + failed). Missing timing is omitted; low sample
                  p95 may be unstable.
                </TooltipContent>
              </Tooltip>
            </div>
            <Scatter
              tools={tools}
              population={data.tools}
              selected={selected}
              onSelect={setSelected}
            />
            <div className="metrics-legend">
              <span>
                <i className="bg-chart-2" />
                &lt;5% failed
              </span>
              <span>
                <i className="bg-chart-3" />
                5–&lt;20%
              </span>
              <span>
                <i className="bg-chart-5" />
                ≥20%
              </span>
            </div>
            {selection && (
              <p
                className="mt-3 text-sm text-muted-foreground tabular-nums"
                aria-live="polite"
              >
                {describe(selection)}
              </p>
            )}
          </section>
          <section className="min-w-0" aria-label="Tool quality trend">
            <div className="mb-2 flex min-h-6 flex-wrap items-center gap-2">
              <h3 className="m-0">Quality over time</h3>
              <span className="rounded-md border border-border px-2 py-0.5 text-xs font-medium text-muted-foreground">
                Estimate
              </span>
              <Tooltip>
                <TooltipTrigger
                  render={
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      aria-label="About quality estimates"
                    />
                  }
                >
                  <InfoIcon />
                </TooltipTrigger>
                <TooltipContent>
                  Jev scores below 40%. Warning rates use assessed calls and can
                  overlap. Unassessed buckets remain unavailable. Both charts
                  use the selected group.
                </TooltipContent>
              </Tooltip>
            </div>
            <p className="metrics-muted mt-0 mb-1">
              {number(judged)}/{number(calls)} assessed
              {calls ? ` · ${percent(judged / calls)}` : ""}
            </p>
            <MetricChart
              label="Tool quality over time"
              labels={buckets.map((b) =>
                b.includes("T")
                  ? `${b.slice(5, 10)} ${b.slice(11, 16)}`
                  : b.slice(5),
              )}
              percentage
              lines
              height={248}
              legend={false}
              axisSide="left"
              xAxisLabel="Call start time"
              series={flags
                .filter((f) => !hidden.includes(f.key))
                .map((f) => ({
                  name: f.label,
                  color: f.fill,
                  values: quality.map((q) =>
                    q.judged ? (q[f.key] / q.judged) * 100 : null,
                  ),
                }))}
            />
            <div className="metrics-legend tool-quality-legend">
              {flags.map((f) => (
                <button
                  key={f.key}
                  type="button"
                  aria-pressed={!hidden.includes(f.key)}
                  onClick={() =>
                    setHidden((prev) =>
                      prev.includes(f.key)
                        ? prev.filter((key) => key !== f.key)
                        : [...prev, f.key],
                    )
                  }
                >
                  <i
                    className="swatch"
                    style={{ "--swatch": f.fill } as CSSProperties}
                  />
                  {f.label}
                </button>
              ))}
            </div>
          </section>
        </div>
      )}
    </section>
  );
}
