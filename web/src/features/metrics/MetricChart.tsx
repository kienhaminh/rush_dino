import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { compact, color, duration } from "./format";
export type ChartSeries = {
  name: string;
  values: (number | null)[];
  color: string;
  opacity?: number;
  dashed?: boolean;
};

function curve(points: [number, number][]) {
  if (!points.length) return "";
  if (points.length === 1) return `M ${points[0]![0]} ${points[0]![1]}`;
  const slopes = points
    .slice(1)
    .map((point, i) => (point[1] - points[i]![1]) / (point[0] - points[i]![0]));
  const tangents = points.map((_, i) =>
    i === 0
      ? slopes[0]!
      : i === points.length - 1
        ? slopes[i - 1]!
        : slopes[i - 1]! * slopes[i]! <= 0
          ? 0
          : (slopes[i - 1]! + slopes[i]!) / 2,
  );
  slopes.forEach((s, i) => {
    if (s === 0) {
      tangents[i] = 0;
      tangents[i + 1] = 0;
      return;
    }
    const a = tangents[i]! / s,
      b = tangents[i + 1]! / s,
      n = a * a + b * b;
    if (n > 9) {
      const limit = 3 / Math.sqrt(n);
      tangents[i] = limit * a * s;
      tangents[i + 1] = limit * b * s;
    }
  });
  return points.reduce((path, p, i) => {
    if (!i) return `M ${p[0]} ${p[1]}`;
    const previous = points[i - 1]!,
      h = (p[0] - previous[0]) / 3;
    return (
      path +
      ` C ${previous[0] + h} ${previous[1] + tangents[i - 1]! * h} ${p[0] - h} ${p[1] - tangents[i]! * h} ${p[0]} ${p[1]}`
    );
  }, "");
}

export function MetricChart({
  label,
  labels,
  series,
  lines = false,
  milliseconds = false,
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
  shadeBetween?: boolean;
  height?: number;
  showLabels?: boolean;
  legend?: boolean;
  legendExtra?: ReactNode;
  axisSide?: "left" | "right";
  xAxisLabel?: string;
}) {
  const container = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  useEffect(() => {
    const element = container.current;
    if (!element) return;
    const observer = new ResizeObserver(([entry]) =>
      setWidth(Math.max(180, entry?.contentRect.width ?? 600)),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const W = width,
    H = height,
    L = axisSide === "left" ? 38 : 0,
    R = axisSide === "right" ? 38 : 8,
    T = 6,
    B = xAxisLabel ? 36 : showLabels ? 20 : 6,
    pw = W - L - R,
    ph = H - T - B;
  const totals = labels.map((_, i) =>
    series.reduce((sum, s) => sum + (s.values[i] ?? 0), 0),
  );
  const measured = lines
    ? series.flatMap((s) => s.values.filter((v): v is number => v != null))
    : totals;
  const highest = Math.max(1, ...measured),
    power = 10 ** Math.floor(Math.log10(highest)),
    unit = highest / power;
  const max =
    ((shadeBetween ? [1, 2, 3, 4, 5, 6, 8, 10] : [1, 2, 4, 5, 10]).find(
      (v) => v >= unit,
    ) ?? 10) * power;
  const stepPower = 10 ** Math.floor(Math.log10(max / 6));
  const tickStep = shadeBetween
    ? ([1, 2, 5, 10].find((v) => v >= max / 6 / stepPower) ?? 10) * stepPower
    : max / 2;
  const ticks = Array.from(
    { length: Math.floor(max / tickStep) + 1 },
    (_, i) => i * tickStep,
  );
  const y = (v: number) => T + ph - (v / max) * ph;
  const x = (i: number) =>
    lines
      ? L + 6 + (i * (pw - 12)) / Math.max(labels.length - 1, 1)
      : L + ((i + 0.5) * pw) / Math.max(labels.length, 1);
  const fmt = milliseconds ? duration : compact;
  const hasData =
    labels.length > 0 &&
    (lines ? measured.length > 0 : totals.some((v) => v > 0));
  const [upper, lower] = series;
  const bands: number[][] = [];
  if (shadeBetween && upper && lower) {
    let indices: number[] = [];
    labels.forEach((_, i) => {
      if (upper.values[i] == null || lower.values[i] == null) {
        if (indices.length) bands.push(indices);
        indices = [];
      } else indices.push(i);
    });
    if (indices.length) bands.push(indices);
  }
  return (
    <div className="metrics-chart" ref={container}>
      {legend && (
        <div className="metrics-legend">
          {series.map((s) => (
            <span key={s.name}>
              {shadeBetween ? (
                <svg
                  className="metrics-line-key"
                  viewBox="0 0 18 3"
                  aria-hidden="true"
                >
                  <line
                    x1="0"
                    x2="18"
                    y1="1.5"
                    y2="1.5"
                    stroke={s.color}
                    strokeWidth="2"
                    strokeDasharray={s.dashed ? "4 3" : undefined}
                  />
                </svg>
              ) : (
                <i style={{ background: s.color, opacity: s.opacity }} />
              )}
              {s.name}
            </span>
          ))}
          {legendExtra && <b className="metrics-legend-extra">{legendExtra}</b>}
        </div>
      )}
      {!hasData ? (
        <p className="metrics-chart-empty">
          No measured activity in this range.
        </p>
      ) : (
        <svg
          className="metrics-plot"
          viewBox={`0 0 ${W} ${H}`}
          style={{ height }}
          role="img"
          aria-label={label}
        >
          <title>{label}</title>
          {ticks.map((v) => (
            <g key={v}>
              <line
                x1={L}
                x2={W - R}
                y1={y(v)}
                y2={y(v)}
                stroke="var(--border)"
                strokeDasharray={shadeBetween ? undefined : "2 4"}
              />
              <text
                x={axisSide === "right" ? W - R + 5 : L - 6}
                y={y(v) + 4}
                textAnchor={axisSide === "right" ? "start" : "end"}
              >
                {fmt(v)}
              </text>
            </g>
          ))}
          {upper &&
            lower &&
            bands.map((indices, index) => (
              <path
                key={`band-${index}`}
                d={
                  indices
                    .map(
                      (i, k) =>
                        `${k ? "L" : "M"} ${x(i)} ${y(upper.values[i]!)}`,
                    )
                    .join(" ") +
                  " " +
                  [...indices]
                    .reverse()
                    .map((i) => `L ${x(i)} ${y(lower.values[i]!)}`)
                    .join(" ") +
                  " Z"
                }
                fill={lower.color}
                opacity=".15"
              />
            ))}
          {lines
            ? (shadeBetween ? [...series].reverse() : series).map((s) => {
                const segments: [number, number][][] = [];
                let points: [number, number][] = [];
                s.values.forEach((v, i) => {
                  if (v == null) {
                    if (points.length) segments.push(points);
                    points = [];
                  } else points.push([x(i), y(v)]);
                });
                if (points.length) segments.push(points);
                return (
                  <g key={s.name}>
                    {segments.map((p, i) => (
                      <path
                        key={i}
                        d={
                          shadeBetween
                            ? p
                                .map(
                                  (q, k) => `${k ? "L" : "M"} ${q[0]} ${q[1]}`,
                                )
                                .join(" ")
                            : curve(p)
                        }
                        fill="none"
                        stroke={s.color}
                        strokeWidth={s.dashed ? 1.5 : shadeBetween ? 2.5 : 1.75}
                        strokeDasharray={s.dashed ? "5 4" : undefined}
                        strokeLinecap="round"
                        strokeLinejoin="round"
                      />
                    ))}
                    {s.values.map((v, i) =>
                      v == null ? null : (
                        <circle
                          key={i}
                          cx={x(i)}
                          cy={y(v)}
                          r={
                            shadeBetween ||
                            i === s.values.length - 1 ||
                            s.values[i + 1] == null
                              ? 2.8
                              : 4
                          }
                          fill={
                            shadeBetween && s.dashed && lower?.values[i] != null
                              ? "transparent"
                              : shadeBetween ||
                                  i === s.values.length - 1 ||
                                  s.values[i + 1] == null
                                ? s.color
                                : "transparent"
                          }
                        >
                          <title>
                            {labels[i]} · {s.name}: {fmt(v)}
                          </title>
                        </circle>
                      ),
                    )}
                  </g>
                );
              })
            : labels.map((l, i) => {
                let value = 0;
                return (
                  <g key={`${l}-${i}`}>
                    {series.map((s) => {
                      const v = s.values[i] ?? 0;
                      value += v;
                      return (
                        <rect
                          key={s.name}
                          x={x(i) - (pw / labels.length) * 0.275}
                          y={y(value)}
                          width={(pw / labels.length) * 0.55}
                          height={(v / max) * ph}
                          fill={s.color}
                          opacity={s.opacity}
                        >
                          <title>
                            {l} · {s.name}: {compact(v)}
                          </title>
                        </rect>
                      );
                    })}
                  </g>
                );
              })}
          {showLabels &&
            labels.map((l, i) =>
              i %
                Math.max(
                  1,
                  Math.ceil(labels.length / (width < 400 ? 3 : 6)),
                ) ===
                0 ||
              (shadeBetween && i === labels.length - 1) ? (
                <text
                  key={`${l}-${i}`}
                  x={x(i)}
                  y={H - (xAxisLabel ? 22 : 3)}
                  textAnchor="middle"
                >
                  <title>{l}</title>
                  {l.length > 18 ? `${l.slice(0, 17)}…` : l}
                </text>
              ) : null,
            )}
          {xAxisLabel && (
            <text x={L + pw / 2} y={H - 3} textAnchor="middle">
              {xAxisLabel}
            </text>
          )}
        </svg>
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
  const max = Math.max(...values, 0),
    min = values.length ? Math.min(...values) : 0;
  return (
    <svg
      className="metrics-spark"
      viewBox="0 0 240 26"
      aria-hidden="true"
      preserveAspectRatio="none"
    >
      <path
        d={values
          .map(
            (v, i) =>
              `${i ? "L" : "M"} ${(i * 240) / Math.max(values.length - 1, 1)} ${23 - ((v - min) / (max - min || 1)) * 18}`,
          )
          .join(" ")}
        fill="none"
        stroke={color(index)}
        strokeWidth="1.5"
        vectorEffect="non-scaling-stroke"
        strokeLinejoin="round"
      />
    </svg>
  );
}
