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
      <div className="metrics-toolbar mb-3 min-h-7">
        <h2 className="m-0">Prompt breakdown</h2>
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
        <div className="grid min-w-0 grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)] items-start gap-x-9 gap-y-4 max-sm:grid-cols-1 max-sm:gap-5">
          <div className="contents min-w-0">
            {allTokens > 0 ? (
              <MetricChart
                label={`Prompt token breakdown by ${groupBy}`}
                labels={groups.map((group) => groupLabel(group.key, groupBy))}
                series={chartSeries}
                height={330}
                showLabels={false}
              />
            ) : (
              <p className="metrics-muted grid min-h-[120px] place-items-center text-sm">
                Prompt breakdowns were recorded, with zero tokens across the
                selected parts.
              </p>
            )}
            <p className="metrics-muted col-span-full row-start-2 m-0 text-sm max-sm:row-start-3">
              {groupBy === "day" && "Day groups use UTC. "}
              Mean prompt breakdown is estimated per call; totals multiply each
              mean by its group’s call count. Skill and agent indexes are part
              of L2 slow.
            </p>
          </div>
          <div className="col-start-2 row-start-1 min-w-0 max-sm:col-start-1 max-sm:row-start-2">
            <h3 className="mt-0 mb-2">Totals</h3>
            <div className="flex flex-col">
              {totals.map((part) => (
                <div
                  className="flex min-h-7 min-w-0 items-center gap-2 text-sm"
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
                  <span className="metrics-muted min-w-[48px] shrink-0 text-right text-sm tabular-nums">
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
