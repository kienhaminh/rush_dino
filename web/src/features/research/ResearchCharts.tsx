import { StatusDot } from "@/components/ui/status-dot";
import type { ResearchExperiment, ResearchRun } from "./api";
import { formatMetric, shortName } from "./researchMeta";

/**
 * The live comparison: every experiment with a primary metric, highest
 * first, as a bar per row. A running run heads it with its progress.
 */
export function ComparisonCard({
  rows,
  activeRun,
  selectedId,
  percent,
}: {
  rows: { experiment: ResearchExperiment; value: number }[];
  activeRun?: ResearchRun;
  selectedId?: string;
  percent: boolean;
}) {
  if (rows.length === 0) return null;
  const max = Math.max(...rows.map((row) => row.value), percent ? 100 : 0);
  return (
    <figure
      aria-label="Live comparison"
      className="flex flex-col gap-2 rounded-xl bg-item px-3 py-2.5"
    >
      {activeRun ? (
        <figcaption className="flex items-center gap-2 font-mono text-xs text-subtle-foreground">
          <StatusDot status="running" size="sm" />
          {activeRun.label}
          {activeRun.sessionsTotal
            ? ` · ${activeRun.sessionsDone} of ${activeRun.sessionsTotal} sessions`
            : null}
        </figcaption>
      ) : (
        <figcaption className="text-xs text-subtle-foreground">
          Comparison
        </figcaption>
      )}
      {rows.map(({ experiment, value }) => {
        const width = max > 0 ? Math.max(2, (value / max) * 100) : 0;
        const selected = experiment.id === selectedId;
        return (
          <div
            key={experiment.id}
            className="grid grid-cols-[7.5rem_minmax(0,1fr)_3.5rem] items-center gap-2 text-xs"
          >
            <span
              className={`truncate font-mono ${selected ? "text-foreground" : "text-muted-foreground"}`}
              title={experiment.title}
            >
              {shortName(experiment)}
            </span>
            <span className="h-1.5 overflow-hidden rounded-full bg-hair">
              <span
                className={`block h-full rounded-full ${selected ? "bg-signal" : "bg-icon"}`}
                style={{ width: `${width}%` }}
              />
            </span>
            <span className="text-right font-mono text-foreground tabular-nums">
              {formatMetric(value, percent)}
            </span>
          </div>
        );
      })}
    </figure>
  );
}

/** The primary metric over sessions as a line, with a few y ticks. */
export function SeriesChart({
  series,
  label,
  percent,
}: {
  series: number[];
  label: string;
  percent: boolean;
}) {
  if (series.length < 2) {
    return (
      <p className="px-3 py-2 text-sm text-muted-foreground">
        The chart appears once a run reports two or more sessions.
      </p>
    );
  }
  const width = 260;
  const height = 120;
  const lo = Math.min(...series);
  const hi = Math.max(...series);
  const pad = Math.max((hi - lo) * 0.15, 1);
  const min = lo - pad;
  const max = hi + pad;
  const x = (i: number) => (i / (series.length - 1)) * width;
  const y = (v: number) => height - ((v - min) / (max - min)) * height;
  const points = series.map((v, i) => `${x(i).toFixed(1)},${y(v).toFixed(1)}`);
  const ticks = [max, (max + min) / 2, min];
  return (
    <div className="flex flex-col gap-1 px-3 py-2">
      <div className="flex gap-2">
        <div className="flex flex-col justify-between py-0.5 text-right font-mono text-xs text-subtle-foreground tabular-nums">
          {ticks.map((tick) => (
            <span key={tick}>{formatMetric(tick, percent)}</span>
          ))}
        </div>
        <svg
          role="img"
          aria-label={`${label} over ${series.length} sessions, last ${formatMetric(series[series.length - 1], percent)}`}
          viewBox={`0 0 ${width} ${height}`}
          preserveAspectRatio="none"
          className="h-28 min-w-0 flex-1 overflow-visible text-signal"
        >
          {ticks.map((tick) => (
            <line
              key={tick}
              x1={0}
              x2={width}
              y1={y(tick)}
              y2={y(tick)}
              className="stroke-hair"
              strokeWidth={1}
              vectorEffect="non-scaling-stroke"
            />
          ))}
          <polyline
            points={points.join(" ")}
            fill="none"
            stroke="currentColor"
            strokeWidth={1.75}
            strokeLinejoin="round"
            vectorEffect="non-scaling-stroke"
          />
        </svg>
      </div>
      <div className="flex justify-between pl-8 font-mono text-xs text-subtle-foreground">
        <span>0</span>
        <span>{series.length} sessions</span>
      </div>
    </div>
  );
}
