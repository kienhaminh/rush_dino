import type { ReactNode } from "react";
import {
  Area,
  CartesianGrid,
  ComposedChart,
  Bar,
  Line,
  LineChart,
  XAxis,
  YAxis,
} from "recharts";
import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@/components/ui/chart";
import { compact, color, duration, number } from "./format";
import type { CSSProperties } from "react";

export type ChartSeries = {
  name: string;
  values: (number | null)[];
  color: string;
  opacity?: number;
  dashed?: boolean;
};

export function MetricChart({
  label,
  labels,
  series,
  lines = false,
  milliseconds = false,
  percentage = false,
  shadeBetween = false,
  height = 240,
  showLabels = true,
  legend = true,
  legendExtra,
  axisSide = "right",
  xAxisLabel,
}: {
  label: string;
  labels: string[];
  series: ChartSeries[];
  lines?: boolean;
  milliseconds?: boolean;
  percentage?: boolean;
  shadeBetween?: boolean;
  height?: number;
  showLabels?: boolean;
  legend?: boolean;
  legendExtra?: ReactNode;
  axisSide?: "left" | "right";
  xAxisLabel?: string;
}) {
  const config: ChartConfig = Object.fromEntries(
    series.map((s, i) => [`series${i}`, { label: s.name, color: s.color }]),
  );
  const data = labels.map((bucket, i) => ({
    bucket,
    ...Object.fromEntries(
      series.map((s, j) => [`series${j}`, s.values[i] ?? null]),
    ),
    cacheBand:
      shadeBetween &&
      series[0]?.values[i] != null &&
      series[1]?.values[i] != null
        ? [series[1].values[i], series[0].values[i]]
        : null,
  }));
  const hasData =
    labels.length > 0 &&
    series.some((s) => s.values.some((v) => v != null && (lines || v > 0)));
  const fmt = percentage
    ? (value: number) => `${compact(value)}%`
    : milliseconds
      ? duration
      : compact;
  const detailFormat = percentage
    ? (value: number) => `${number(value)}%`
    : milliseconds
      ? duration
      : number;
  return (
    <div className="min-w-0">
      {legend && (
        <div className="metrics-legend">
          {series.map((s) => (
            <span key={s.name}>
              <i
                className={shadeBetween ? "metrics-line-key" : "swatch"}
                data-dashed={(shadeBetween && s.dashed) || undefined}
                style={
                  {
                    "--swatch": s.color,
                    opacity: shadeBetween ? undefined : s.opacity,
                  } as CSSProperties
                }
              />
              {s.name}
            </span>
          ))}
          {legendExtra && (
            <b className="ml-auto text-sm font-medium text-foreground tabular-nums">
              {legendExtra}
            </b>
          )}
        </div>
      )}
      {!hasData ? (
        <p className="grid min-h-[120px] place-items-center text-sm text-muted-foreground">
          No measured activity in this range.
        </p>
      ) : (
        <ChartContainer
          config={config}
          className="block min-w-0 w-full aspect-auto overflow-visible"
          style={{ height }}
          role="group"
          aria-label={label}
        >
          <ComposedChart
            accessibilityLayer
            data={data}
            margin={{
              top: 8,
              right: axisSide === "right" ? 2 : 8,
              left: axisSide === "left" ? 0 : 8,
              bottom: xAxisLabel ? 22 : 0,
            }}
          >
            <CartesianGrid
              vertical={false}
              stroke="var(--border)"
              strokeDasharray="2 4"
            />
            <XAxis
              dataKey="bucket"
              hide={!showLabels}
              axisLine={false}
              tickLine={false}
              tickMargin={8}
              minTickGap={24}
              height={26}
              label={
                xAxisLabel
                  ? {
                      value: xAxisLabel,
                      position: "bottom",
                      offset: 8,
                      fill: "var(--muted-foreground)",
                      fontSize: 11,
                    }
                  : undefined
              }
            />
            <YAxis
              orientation={axisSide}
              axisLine={false}
              tickLine={false}
              tickFormatter={fmt}
              width={milliseconds ? 54 : 44}
              tickCount={3}
              domain={[0, "auto"]}
            />
            <ChartTooltip
              cursor={
                lines
                  ? { stroke: "var(--border)" }
                  : { fill: "var(--muted)", fillOpacity: 0.35 }
              }
              content={
                <ChartTooltipContent
                  labelFormatter={(_, payload) => payload[0]?.payload.bucket}
                  formatter={(value, name, item) => (
                    <>
                      <i
                        className="swatch size-2 shrink-0 rounded-sm"
                        style={{ "--swatch": item.color } as CSSProperties}
                      />
                      <span className="text-muted-foreground">
                        {config[String(name)]?.label ?? name}
                      </span>
                      <span className="ml-auto font-mono font-medium tabular-nums">
                        {typeof value === "number" ? detailFormat(value) : "—"}
                      </span>
                    </>
                  )}
                />
              }
            />
            {shadeBetween && (
              <Area
                dataKey="cacheBand"
                type="linear"
                fill={series[1]?.color}
                fillOpacity={0.15}
                stroke="none"
                tooltipType="none"
                connectNulls={false}
                isAnimationActive={false}
              />
            )}
            {series.map((s, i) =>
              lines ? (
                <Line
                  key={s.name}
                  dataKey={`series${i}`}
                  type={shadeBetween ? "linear" : "monotone"}
                  stroke={s.color}
                  strokeWidth={2}
                  strokeDasharray={s.dashed ? "4 3" : undefined}
                  strokeOpacity={s.opacity}
                  dot={{ r: 2.8, fill: s.color, strokeWidth: 0 }}
                  activeDot={{ r: 4 }}
                  connectNulls={false}
                  isAnimationActive={false}
                />
              ) : (
                <Bar
                  key={s.name}
                  dataKey={`series${i}`}
                  stackId="total"
                  fill={s.color}
                  fillOpacity={s.opacity}
                  maxBarSize={80}
                  isAnimationActive={false}
                />
              ),
            )}
          </ComposedChart>
        </ChartContainer>
      )}
    </div>
  );
}

export function Sparkline({
  values,
  index,
}: {
  values: number[];
  index: number;
}) {
  return (
    <ChartContainer
      config={{}}
      className="mt-2 block w-full aspect-auto"
      style={{ height: 26 }}
      aria-hidden="true"
    >
      <LineChart
        data={values.map((value) => ({ value }))}
        margin={{ top: 3, right: 1, bottom: 3, left: 1 }}
        accessibilityLayer={false}
      >
        <YAxis hide domain={["dataMin", "dataMax"]} />
        <Line
          dataKey="value"
          type="linear"
          stroke={color(index)}
          strokeWidth={1.5}
          dot={false}
          isAnimationActive={false}
        />
      </LineChart>
    </ChartContainer>
  );
}
