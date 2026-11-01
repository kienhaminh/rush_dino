import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { MetricsSkeleton } from "./MetricsSkeleton";
import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { MessageTraceButton } from "@/features/chat/MessageTrace";
import { messageOf } from "@/lib/http";
import {
  compact,
  color,
  duration,
  label,
  money,
  number,
  percent,
} from "./format";
import { MetricChart } from "./MetricChart";
import {
  analysisApi,
  analysisKeys,
  type AnalysisGroupBy,
  type BottlenecksResponse,
  type CatalogDimension,
  type CohortDelta,
  type CohortFigures,
  type CohortFilter,
  type CompareResponse,
} from "./analysis-api";
import type { MetricsRange } from "./api";

type AnalysisPanelProps = {
  from: string;
  range: MetricsRange;
  active?: boolean;
};

const promptParts = [
  { key: "l1Static", label: "L1 static", series: 6 },
  { key: "l2Slow", label: "L2 slow", series: 4 },
  { key: "l3Fast", label: "L3 fast", series: 7 },
  { key: "toolDefinitions", label: "Tool definitions", series: 3 },
  { key: "history", label: "History", series: 2 },
  { key: "ephemeralContext", label: "Ephemeral context", series: 1 },
  { key: "toolResults", label: "Tool results", series: 5 },
  { key: "unattributed", label: "Unattributed", series: 8 },
] as const;

const breakdownGroups: { id: AnalysisGroupBy; title: string }[] = [
  { id: "day", title: "Day" },
  { id: "agent", title: "Agent" },
  { id: "model", title: "Model" },
];

function promptPartLabel(part: string) {
  return promptParts.find((item) => item.key === part)?.label ?? label(part);
}

function QueryStatus({
  pending,
  error,
  retry,
  view,
}: {
  view: string;
  pending: boolean;
  error: unknown;
  retry: () => unknown;
}) {
  if (pending) return <MetricsSkeleton view={view} />;
  if (error)
    return (
      <div
        className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-destructive/30 bg-destructive/5 p-3 text-sm text-destructive"
        role="alert"
      >
        <span>{messageOf(error)}</span>
        <Button size="sm" variant="outline" onClick={() => void retry()}>
          Retry
        </Button>
      </div>
    );
  return null;
}

function promptTotal(groups: CompareResponse["groups"]) {
  return promptParts.map((part) => ({
    ...part,
    tokens: (groups ?? []).reduce(
      (sum, group) =>
        sum +
        (group.figures.meanPromptBreakdown[part.key] ?? 0) *
          group.figures.calls,
      0,
    ),
  }));
}

function groupLabel(value: string | null, by: AnalysisGroupBy) {
  if (value == null || value === "") return "Unattributed";
  if (by === "day") {
    const date = new Date(`${value}T00:00:00Z`);
    return Number.isNaN(date.getTime())
      ? value
      : new Intl.DateTimeFormat(undefined, {
          month: "short",
          day: "numeric",
          timeZone: "UTC",
        }).format(date);
  }
  return value;
}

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
                    className="size-2 shrink-0 rounded-sm"
                    style={{ background: color(part.series) }}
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

const dimensions: {
  id: CatalogDimension;
  label: string;
  field: keyof CohortFilter;
}[] = [
  { id: "model", label: "Model", field: "model" },
  { id: "agent", label: "Agent", field: "agentId" },
  { id: "epoch", label: "Epoch", field: "epochId" },
  { id: "purpose", label: "Purpose", field: "purpose" },
];

function hasFilters(filters: CohortFilter) {
  return Object.values(filters).some((value) => Boolean(value?.trim()));
}

function CohortPicker({
  title,
  filters,
  setFilters,
  options,
  catalogLoaded,
  catalogError,
}: {
  title: string;
  filters: CohortFilter;
  setFilters: (next: (current: CohortFilter) => CohortFilter) => void;
  options?: Record<CatalogDimension, string[]>;
  catalogLoaded: boolean;
  catalogError: boolean;
}) {
  return (
    <section className="metrics-cohort min-w-0">
      <h3 className="metrics-cohort-title">{title}</h3>
      <div className="metrics-cohort-fields">
        {dimensions.map((dimension) => {
          const value = filters[dimension.field] ?? "";
          const available = options?.[dimension.id] ?? [];
          const choices = [...new Set([...available, value].filter(Boolean))];
          return (
            <label key={dimension.id} className="metrics-cohort-row min-w-0">
              <span className="metrics-muted">{dimension.label}</span>
              <div className="metrics-cohort-control min-w-0">
                <Select
                  items={[
                    { value: "", label: "Any" },
                    ...choices.map((choice) => ({
                      value: choice,
                      label:
                        dimension.id === "epoch"
                          ? `Epoch ${choice.slice(-8)}`
                          : dimension.id === "purpose"
                            ? label(choice)
                            : choice,
                    })),
                  ]}
                  value={value}
                  onValueChange={(next) =>
                    setFilters((current) => ({
                      ...current,
                      [dimension.field]: next || undefined,
                    }))
                  }
                >
                  <SelectTrigger
                    size="sm"
                    variant="secondary"
                    aria-label={`${title} ${dimension.label}`}
                    className="w-full max-w-full"
                    disabled={choices.length === 0}
                  >
                    <SelectValue placeholder="Any" />
                  </SelectTrigger>
                  <SelectContent align="start" alignItemWithTrigger={false}>
                    <SelectGroup>
                      <SelectItem value="">Any</SelectItem>
                      {choices.map((choice) => (
                        <SelectItem key={choice} value={choice}>
                          {dimension.id === "epoch"
                            ? `Epoch ${choice.slice(-8)}`
                            : dimension.id === "purpose"
                              ? label(choice)
                              : choice}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
                {choices.length === 0 ? (
                  <span className="metrics-muted mt-1 block text-xs">
                    {catalogLoaded
                      ? "No recorded values in this range."
                      : catalogError
                        ? "Options unavailable; retry above."
                        : "Loading recorded values…"}
                  </span>
                ) : null}
              </div>
            </label>
          );
        })}
      </div>
    </section>
  );
}

type MetricRow = {
  label: string;
  a: number | null;
  b: number | null;
  delta: number | null;
  format: (value: number | null) => string;
  formatDelta: (value: number | null) => string;
  better: "lower" | "higher" | null;
};

const formatCount = (value: number | null) =>
  value == null ? "—" : number(value);
const formatTokens = (value: number | null) =>
  value == null ? "—" : number(value);
const formatRateDelta = (value: number | null) =>
  value == null ? "—" : `${signed(value * 100, 1)} pp`;
const formatCost = (value: number | null) =>
  value == null ? "—" : money(value / 1_000_000);
const formatCostDelta = (value: number | null) =>
  value == null
    ? "—"
    : value === 0
      ? money(0)
      : `${value > 0 ? "+" : "−"}${money(Math.abs(value) / 1_000_000)}`;

function signed(value: number, fractionDigits = 0) {
  if (value === 0) return "0";
  const formatted = new Intl.NumberFormat(undefined, {
    maximumFractionDigits: fractionDigits,
  }).format(Math.abs(value));
  return `${value > 0 ? "+" : "−"}${formatted}`;
}

function compareRows(
  a: CohortFigures,
  b: CohortFigures,
  delta: CohortDelta,
): MetricRow[] {
  const rows: MetricRow[] = [
    {
      label: "Turns",
      a: a.turns,
      b: b.turns,
      delta: delta.turns,
      format: formatCount,
      formatDelta: formatSignedTokens,
      better: null,
    },
    {
      label: "LLM calls",
      a: a.calls,
      b: b.calls,
      delta: delta.calls,
      format: formatCount,
      formatDelta: formatSignedTokens,
      better: null,
    },
    {
      label: "Prompt / turn",
      a: a.tokensPerTurn.prompt,
      b: b.tokensPerTurn.prompt,
      delta: delta.tokensPerTurn.prompt,
      format: formatTokens,
      formatDelta: formatSignedTokens,
      better: "lower",
    },
    {
      label: "Completion / turn",
      a: a.tokensPerTurn.completion,
      b: b.tokensPerTurn.completion,
      delta: delta.tokensPerTurn.completion,
      format: formatTokens,
      formatDelta: formatSignedTokens,
      better: "lower",
    },
    {
      label: "Cache read / turn",
      a: a.tokensPerTurn.cacheRead,
      b: b.tokensPerTurn.cacheRead,
      delta: delta.tokensPerTurn.cacheRead,
      format: formatTokens,
      formatDelta: formatSignedTokens,
      better: "higher",
    },
    {
      label: "Cache write / turn",
      a: a.tokensPerTurn.cacheWrite,
      b: b.tokensPerTurn.cacheWrite,
      delta: delta.tokensPerTurn.cacheWrite,
      format: formatTokens,
      formatDelta: formatSignedTokens,
      better: null,
    },
    {
      label: "Cache hit rate",
      a: a.cacheHitRate,
      b: b.cacheHitRate,
      delta: delta.cacheHitRate,
      format: percent,
      formatDelta: formatRateDelta,
      better: "higher",
    },
    {
      label: "Cost / turn",
      a: a.costPerTurnMicroUsd,
      b: b.costPerTurnMicroUsd,
      delta: delta.costPerTurnMicroUsd,
      format: formatCost,
      formatDelta: formatCostDelta,
      better: "lower",
    },
    {
      label: "Latency p50",
      a: a.latencyP50Ms,
      b: b.latencyP50Ms,
      delta: delta.latencyP50Ms,
      format: duration,
      formatDelta: formatSignedDuration,
      better: "lower",
    },
    {
      label: "Latency p95",
      a: a.latencyP95Ms,
      b: b.latencyP95Ms,
      delta: delta.latencyP95Ms,
      format: duration,
      formatDelta: formatSignedDuration,
      better: "lower",
    },
    {
      label: "LLM iterations / turn",
      a: a.llmIterationsPerTurn,
      b: b.llmIterationsPerTurn,
      delta: delta.llmIterationsPerTurn,
      format: number,
      formatDelta: formatSignedDecimal,
      better: "lower",
    },
    {
      label: "Tool calls / turn",
      a: a.toolCallsPerTurn,
      b: b.toolCallsPerTurn,
      delta: delta.toolCallsPerTurn,
      format: number,
      formatDelta: formatSignedDecimal,
      better: "lower",
    },
    {
      label: "Failure rate",
      a: a.failureRate,
      b: b.failureRate,
      delta: delta.failureRate,
      format: percent,
      formatDelta: formatRateDelta,
      better: "lower",
    },
  ];

  promptParts.forEach((part) => {
    const aHasBreakdown =
      a.calls > 0 && Object.keys(a.meanPromptBreakdown).length > 0;
    const bHasBreakdown =
      b.calls > 0 && Object.keys(b.meanPromptBreakdown).length > 0;
    const aValue = aHasBreakdown
      ? (a.meanPromptBreakdown[part.key] ?? 0)
      : null;
    const bValue = bHasBreakdown
      ? (b.meanPromptBreakdown[part.key] ?? 0)
      : null;
    const deltaValue =
      aValue == null || bValue == null
        ? null
        : (delta.meanPromptBreakdown[part.key] ?? bValue - aValue);
    rows.push({
      label: `${part.label} / call`,
      a: aValue,
      b: bValue,
      delta: deltaValue,
      format: (value) => (value == null ? "—" : number(value)),
      formatDelta: formatSignedTokens,
      better: "lower",
    });
  });
  return rows;
}

function formatSignedTokens(value: number | null) {
  return value == null ? "—" : value === 0 ? "0" : signed(value);
}
function formatSignedDuration(value: number | null) {
  return value == null ? "—" : value === 0 ? "0 ms" : `${signed(value)} ms`;
}
function formatSignedDecimal(value: number | null) {
  return value == null ? "—" : signed(value, 1);
}

function CompareTable({ response }: { response: CompareResponse }) {
  const a = response.a?.figures;
  const b = response.b?.figures;
  const delta = response.delta;
  if (!a || !b || !delta)
    return (
      <p className="metrics-muted py-6" role="status">
        The server returned no comparison for these filters.
      </p>
    );

  const rows = compareRows(a, b, delta);
  return (
    <div className="metrics-comparison-table min-w-0">
      <table className="metrics-table w-full table-fixed text-[10.5px] sm:text-sm">
        <thead>
          <tr>
            <th scope="col" className="w-[40%]">
              Figure
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              A
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              B
            </th>
            <th scope="col" className="w-[20%] text-right font-mono">
              B − A
            </th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const improved =
              row.better == null || row.delta == null || row.delta === 0
                ? null
                : row.better === "lower"
                  ? row.delta < 0
                  : row.delta > 0;
            const deltaClass =
              improved == null
                ? ""
                : improved
                  ? "metrics-improved"
                  : "text-destructive";
            return (
              <tr key={row.label}>
                <th scope="row" className="break-words text-left font-normal">
                  {row.label}
                </th>
                <td className="break-words text-right font-mono tabular-nums">
                  {row.format(row.a)}
                </td>
                <td className="break-words text-right font-mono tabular-nums">
                  {row.format(row.b)}
                </td>
                <td
                  className={`break-words text-right font-mono tabular-nums ${deltaClass}`}
                  aria-label={`${row.label} change ${row.formatDelta(row.delta)}`}
                >
                  {row.formatDelta(row.delta)}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {response.rolledUpThrough ? (
        <p className="metrics-muted mt-3 text-xs">
          Days through {response.rolledUpThrough} use daily rollups; latency is
          approximate.
        </p>
      ) : null}
    </div>
  );
}

export function ComparePanel({
  from,
  range,
  active = true,
}: AnalysisPanelProps) {
  const [a, setA] = useState<CohortFilter>({});
  const [b, setB] = useState<CohortFilter>({});
  const hasAnyFilters = hasFilters(a) || hasFilters(b);
  const catalog = useQuery({
    enabled: active,
    queryKey: analysisKeys.catalog(from, range),
    queryFn: ({ signal }) => analysisApi.catalog(from, signal),
  });
  const comparison = useQuery({
    queryKey: analysisKeys.compare(from, range, a, b),
    queryFn: ({ signal }) => analysisApi.compare(from, a, b, signal),
    enabled: active && hasAnyFilters,
  });
  const setAFilter = (next: (current: CohortFilter) => CohortFilter) =>
    setA(next);
  const setBFilter = (next: (current: CohortFilter) => CohortFilter) =>
    setB(next);

  if (catalog.isPending) return <MetricsSkeleton view="compare" />;

  return (
    <div className="metrics-comparison min-w-0">
      {catalog.isError ? (
        <div
          className="flex flex-wrap items-center justify-between gap-3 rounded-lg border p-3 text-sm"
          role="status"
        >
          <span className="metrics-muted">
            Recorded filter values could not be loaded. Retry to choose values.
          </span>
          <Button
            size="sm"
            variant="outline"
            onClick={() => void catalog.refetch()}
          >
            Retry options
          </Button>
        </div>
      ) : null}

      <div className="metrics-cohorts min-w-0">
        <CohortPicker
          title="Cohort A"
          filters={a}
          setFilters={setAFilter}
          options={catalog.data}
          catalogLoaded={catalog.isSuccess}
          catalogError={catalog.isError}
        />
        <CohortPicker
          title="Cohort B"
          filters={b}
          setFilters={setBFilter}
          options={catalog.data}
          catalogLoaded={catalog.isSuccess}
          catalogError={catalog.isError}
        />
      </div>

      {!hasAnyFilters ? (
        <p className="metrics-muted metrics-comparison-hint">
          Choose at least one filter for cohort A or B to compare them.
        </p>
      ) : (
        <>
          <QueryStatus
            view="compare"
            pending={comparison.isPending}
            error={comparison.error}
            retry={comparison.refetch}
          />
          {comparison.data && !comparison.isError ? (
            <CompareTable response={comparison.data} />
          ) : null}
        </>
      )}
    </div>
  );
}

type RankedSectionProps = {
  title: string;
  empty: boolean;
  children: React.ReactNode;
  note?: string;
};

function RankedSection({ title, empty, children, note }: RankedSectionProps) {
  return (
    <section className="metrics-ranked-section min-w-0">
      <h3>{title}</h3>
      {note ? (
        <p className="metrics-muted metrics-ranked-note">{note}</p>
      ) : null}
      {empty ? (
        <p className="metrics-muted metrics-ranked-empty">
          Nothing ranked in this range.
        </p>
      ) : (
        <div className="metrics-ranked-rows">{children}</div>
      )}
    </section>
  );
}

function RankedRow({
  title,
  detail,
  traceId,
}: {
  title: string;
  detail: string;
  traceId?: string | null;
}) {
  return (
    <div className="metrics-ranked-row flex min-w-0 items-start gap-3 border-t py-[11px]">
      <div className="min-w-0 flex-1">
        <div className="break-words text-sm font-medium">{title}</div>
        <div className="metrics-muted mt-1 break-words text-xs">{detail}</div>
      </div>
      {traceId ? <MessageTraceButton traceId={traceId} /> : null}
    </div>
  );
}

function shortId(id: string) {
  return id.length > 14 ? `${id.slice(0, 12)}…` : id;
}

function BottlenecksContent({ data }: { data: BottlenecksResponse }) {
  return (
    <div className="metrics-bottlenecks min-w-0">
      <RankedSection title="Prompt parts" empty={data.promptParts.length === 0}>
        {data.promptParts.map((item) => (
          <RankedRow
            key={`${item.part}/${item.within ?? ""}`}
            title={
              item.within
                ? `${promptPartLabel(item.part)} (in ${promptPartLabel(item.within)})`
                : promptPartLabel(item.part)
            }
            detail={`${compact(item.tokens)} tokens · ${percent(item.share)} of prompt`}
            traceId={item.traceIds[0]}
          />
        ))}
      </RankedSection>

      <RankedSection title="Tools" empty={data.tools.length === 0}>
        {data.tools.map((item) => (
          <RankedRow
            key={item.name}
            title={item.name}
            detail={`${number(item.calls)} calls · ${compact(item.resultTokens)} result tokens (mean ${compact(item.meanResultTokens)}) · ${compact(item.carriedTokens)} re-sent later`}
            traceId={item.traceIds[0]}
          />
        ))}
      </RankedSection>

      <RankedSection
        title="Skills"
        empty={data.skills.items.length === 0}
        note={data.skills.note}
      >
        {data.skills.items.map((item) => (
          <RankedRow
            key={item.name}
            title={item.name}
            detail={`Index entry ${number(item.indexEntryTokens)} tokens · ${compact(item.indexTokens)} index tokens across calls · ${number(item.reads)} reads, ${compact(item.readTokens)} tokens · mean turn ${number(item.meanTurnTokensWithRead)} with vs ${number(item.meanTurnTokensWithoutRead)} without`}
          />
        ))}
      </RankedSection>

      <RankedSection title="Cache breaks" empty={data.cacheBreaks.length === 0}>
        {data.cacheBreaks.map((item) => (
          <RankedRow
            key={`${item.conversationId}/${item.agentId ?? ""}`}
            title={`Conversation ${shortId(item.conversationId)}${item.agentId ? ` · ${item.agentId}` : ""}`}
            detail={`${number(item.breaks)} prefix changes · ${compact(item.cacheWriteTokensAfter)} cache-write tokens after`}
          />
        ))}
      </RankedSection>

      <RankedSection title="Loops" empty={data.loops.length === 0}>
        {data.loops.map((item) => (
          <RankedRow
            key={item.traceId}
            title={
              item.conversationId
                ? `Conversation ${shortId(item.conversationId)}`
                : item.agentId
                  ? `Agent ${item.agentId}`
                  : "Long turn"
            }
            detail={`${number(item.llmCalls)} LLM calls · ${number(item.toolCalls)} tool calls · ${compact(item.totalTokens)} tokens`}
            traceId={item.traceId}
          />
        ))}
      </RankedSection>
    </div>
  );
}

export function BottlenecksPanel({
  from,
  range,
  active = true,
}: AnalysisPanelProps) {
  const query = useQuery({
    enabled: active,
    queryKey: analysisKeys.bottlenecks(from, range),
    queryFn: ({ signal }) => analysisApi.bottlenecks(from, signal),
  });
  return (
    <div className="metrics-bottlenecks-panel min-w-0">
      <QueryStatus
        view="bottlenecks"
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      />
      {query.data && !query.isError ? (
        <BottlenecksContent data={query.data} />
      ) : null}
    </div>
  );
}
