import type {
  AnalysisGroupBy,
  CatalogDimension,
  CohortDelta,
  CohortFigures,
  CohortFilter,
  CompareResponse,
} from "./analysis-api";
import type { MetricsRange } from "./api";
import { duration, label, money, number, percent } from "./format";

export type AnalysisPanelProps = {
  from: string;
  range: MetricsRange;
  active?: boolean;
};

export const promptParts = [
  { key: "l1Static", label: "L1 static", series: 6 },
  { key: "l2Slow", label: "L2 slow", series: 4 },
  { key: "l3Fast", label: "L3 fast", series: 7 },
  { key: "toolDefinitions", label: "Tool definitions", series: 3 },
  { key: "history", label: "History", series: 2 },
  { key: "ephemeralContext", label: "Ephemeral context", series: 1 },
  { key: "toolResults", label: "Tool results", series: 5 },
  { key: "unattributed", label: "Unattributed", series: 8 },
] as const;

export const breakdownGroups: { id: AnalysisGroupBy; title: string }[] = [
  { id: "day", title: "Day" },
  { id: "agent", title: "Agent" },
  { id: "model", title: "Model" },
];

export function promptPartLabel(part: string) {
  return promptParts.find((item) => item.key === part)?.label ?? label(part);
}

export function promptTotal(groups: CompareResponse["groups"]) {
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

export function groupLabel(value: string | null, by: AnalysisGroupBy) {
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

export const dimensions: {
  id: CatalogDimension;
  label: string;
  field: keyof CohortFilter;
}[] = [
  { id: "model", label: "Model", field: "model" },
  { id: "agent", label: "Agent", field: "agentId" },
  { id: "purpose", label: "Purpose", field: "purpose" },
];

export function hasFilters(filters: CohortFilter) {
  return Object.values(filters).some((value) => Boolean(value?.trim()));
}

export type MetricRow = {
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

function formatSignedTokens(value: number | null) {
  return value == null ? "—" : value === 0 ? "0" : signed(value);
}
function formatSignedDuration(value: number | null) {
  return value == null ? "—" : value === 0 ? "0 ms" : `${signed(value)} ms`;
}
function formatSignedDecimal(value: number | null) {
  return value == null ? "—" : signed(value, 1);
}

export function compareRows(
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
