import { useState, type CSSProperties } from "react";
import { useQuery } from "@tanstack/react-query";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  analysisApi,
  analysisKeys,
  type AnalysisGroupBy,
} from "./analysis-api";
import {
  breakdownGroups,
  groupLabel,
  promptParts,
  promptTotal,
  type AnalysisPanelProps,
} from "./analysisMeta";
import { color, compact, percent } from "./format";
import { MetricChart } from "./MetricChart";
import { QueryStatus } from "./QueryStatus";

export function BreakdownPanel({
  from,
  range,
  active = true,
}: AnalysisPanelProps) {
  const [groupBy, setGroupBy] = useState<AnalysisGroupBy>("day");
  const query = useQuery({
    enabled: active,
    queryKey: analysisKeys.groups(from, range, groupBy),
    queryFn: ({ signal }) => analysisApi.groups(from, groupBy, signal),
  });
  const groups = query.data?.groups ?? [];
  const hasBreakdown = groups.some(
    ({ figures }) =>
      figures.calls > 0 && Object.keys(figures.meanPromptBreakdown).length > 0,
  );
  const totals = promptTotal(groups);
  const allTokens = totals.reduce((sum, part) => sum + part.tokens, 0);
  const chartSeries = promptParts.map((part) => ({
    name: part.label,
    color: color(part.series),
    values: groups.map(
      ({ figures }) =>
        (figures.meanPromptBreakdown[part.key] ?? 0) * figures.calls,
    ),
  }));

  return (
    <section className="metrics-breakdown min-w-0">
      <div className="metrics-toolbar metrics-breakdown-header">
        <h2>Prompt breakdown</h2>
        <ToggleGroup
          multiple={false}
          value={[groupBy]}
          onValueChange={(value) => {
            if (value[0]) setGroupBy(value[0] as AnalysisGroupBy);
          }}
          size="sm"
          spacing={0.5}
          variant="segmented"
          aria-label="Group breakdown by"
        >
          {breakdownGroups.map((group) => (
            <ToggleGroupItem key={group.id} value={group.id}>
              {group.title}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
      </div>

      <QueryStatus
        view="breakdown"
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      />

      {!query.isPending && !query.isError && !hasBreakdown ? (
        <p className="metrics-muted py-8 text-center">
          No LLM calls with a prompt breakdown in this range.
        </p>
      ) : null}

      {hasBreakdown ? (
        <div className="metrics-breakdown-grid min-w-0">
          <div className="metrics-breakdown-chart min-w-0">
            {allTokens > 0 ? (
              <MetricChart
                label={`Prompt token breakdown by ${groupBy}`}
                labels={groups.map((group) => groupLabel(group.key, groupBy))}
                series={chartSeries}
                height={330}
                showLabels={false}
              />
            ) : (
              <p className="metrics-muted metrics-chart-empty">
                Prompt breakdowns were recorded, with zero tokens across the
                selected parts.
              </p>
            )}
            <p className="metrics-muted metrics-breakdown-note">
              {groupBy === "day" && "Day groups use UTC. "}
              Mean prompt breakdown is estimated per call; totals multiply each
              mean by its group’s call count. Skill and agent indexes are part
              of L2 slow.
            </p>
          </div>
          <div className="metrics-breakdown-totals min-w-0">
            <h3>Totals</h3>
            <div className="flex flex-col">
              {totals.map((part) => (
                <div
                  className="metrics-breakdown-total flex min-w-0 items-center gap-2"
                  key={part.key}
                >
                  <i
                    className="swatch size-2 shrink-0 rounded-sm"
                    style={{ "--swatch": color(part.series) } as CSSProperties}
                    aria-hidden="true"
                  />
                  <span className="min-w-0 flex-1 truncate">{part.label}</span>
                  <span className="shrink-0 font-medium tabular-nums">
                    {compact(part.tokens)}
                  </span>
                  <span className="metrics-muted metrics-breakdown-share shrink-0 text-right tabular-nums">
                    {allTokens > 0 ? percent(part.tokens / allTokens) : "—"}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
