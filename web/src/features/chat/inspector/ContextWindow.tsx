import { useQuery } from "@tanstack/react-query";
import { request, segment } from "@/lib/http";
import { Progress } from "@/components/ui/progress";
import { ContextActions } from "./ContextActions";
import { ContextDetails } from "./ContextDetails";
import { useDeveloperMode } from "@/lib/developerMode";
import { Button } from "@/components/ui/button";
import type { Conversation } from "../api";
import type { CSSProperties } from "react";

type Span = {
  spanId: string;
  parentSpanId: string | null;
  kind: string;
  status: string;
  model: string | null;
  provider: string | null;
  conversationId: string | null;
  promptTokens: number | null;
  completionTokens: number | null;
  startedAt: string;
  inputExcerpt?: string | null;
  attributes: {
    purpose?: string;
    promptBreakdown?: Record<string, unknown>;
    breakdownScaled?: boolean;
  } | null;
};
const compact = (n: number) =>
  new Intl.NumberFormat(undefined, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(n);
const tokens = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) && value >= 0
    ? value
    : null;
const keys = [
  "l1Static",
  "l2Slow",
  "l3Fast",
  "toolDefinitions",
  "history",
  "ephemeralContext",
  "toolResults",
  "unattributed",
];
const labels = [
  "System prompt",
  "Workspace instructions",
  "Session context",
  "Tool definitions",
  "Messages",
  "Attached context",
  "Tool results",
  "Other input",
];
const mainCalls = new Set(["chat", "tool_loop", "wrap_up"]);

export function ContextWindow({
  conversation,
  enabled,
  compact: compactView = false,
}: {
  conversation?: Conversation;
  enabled: boolean;
  compact?: boolean;
}) {
  const developerMode = useDeveloperMode();
  const recorded = conversation?.latestMetrics;
  const compacted =
    !!recorded?.compactedAt &&
    (!recorded.measuredAt ||
      Date.parse(recorded.compactedAt) >= Date.parse(recorded.measuredAt));
  const metrics = compacted ? null : recorded;
  const turnInput = tokens(metrics?.promptTokens);
  const cacheRead = tokens(metrics?.cacheReadTokens);
  const cacheRate =
    turnInput !== null &&
    turnInput > 0 &&
    cacheRead !== null &&
    cacheRead <= turnInput
      ? (cacheRead / turnInput) * 100
      : null;
  const traceId = conversation?.messages
    .slice()
    .reverse()
    .find(
      (message) => message.role === "assistant" && message.traceId,
    )?.traceId;
  const trace = useQuery({
    queryKey: ["context-trace", traceId, metrics?.measuredAt],
    queryFn: ({ signal }) =>
      request<{ spans: Span[] }>(`/api/traces/${segment(traceId!)}`, {
        signal,
      }),
    enabled: enabled && !!traceId && !!metrics,
    staleTime: 5000,
  });
  const root = trace.data?.spans.find(
    (item) => !item.parentSpanId && item.conversationId === conversation?.id,
  );
  const span = trace.data?.spans
    .filter(
      (item) =>
        item.kind === "llm_call" &&
        item.status === "ok" &&
        item.conversationId === conversation?.id &&
        item.model === (root?.model ?? metrics?.model) &&
        item.provider === (root?.provider ?? metrics?.provider) &&
        (!root || item.parentSpanId === root.spanId) &&
        mainCalls.has(item.attributes?.purpose ?? ""),
    )
    .sort((a, b) => b.startedAt.localeCompare(a.startedAt))[0];
  const scaled = span?.attributes?.breakdownScaled;
  const input = tokens(span?.promptTokens);
  // Turn promptTokens sums every call; it is never a context-window measurement.
  const used =
    tokens(metrics?.contextTokens) ??
    (input === null ? null : input + (tokens(span?.completionTokens) ?? 0));
  const limit =
    metrics?.limitTokens && metrics.limitTokens > 0
      ? metrics.limitTokens
      : null;
  const estimated = scaled === false;
  const amount = (value: number, estimate = estimated) =>
    `${estimate ? "≈" : ""}${compact(value)}`;
  const breakdown = span?.attributes?.promptBreakdown;
  const definition = breakdown?.toolDefinitions as
    | {
        total?: unknown;
      }
    | undefined;
  const parts = keys.map((key, index) => ({
    label: labels[index],
    tokens: tokens(
      key === "toolDefinitions" ? definition?.total : breakdown?.[key],
    ),
    color: `var(--chart-${index + 1})`,
  }));
  const sum = parts.reduce((total, part) => total + (part.tokens ?? 0), 0);
  const hasParts =
    parts.every((part) => part.tokens !== null) &&
    (scaled !== true ||
      (input !== null && Math.abs(sum - input) <= parts.length));
  const rows = hasParts
    ? parts.map((part) => ({ ...part, tokens: part.tokens! }))
    : used === null
      ? []
      : [
          {
            label: "Used context",
            tokens: used,
            color: "var(--chart-1)",
          },
        ];
  // Without Developer mode the meter is one bar of used context.
  const meterRows =
    developerMode || used === null
      ? rows
      : [{ label: "Used context", tokens: used, color: "var(--chart-1)" }];
  const free = limit && used !== null ? Math.max(0, limit - used) : null;
  if (compactView) {
    if (!metrics || used === null || !limit) return <span>Unavailable</span>;
    const percent = (used / limit) * 100;
    return (
      <div className="flex items-center gap-2">
        <Progress
          className="w-20"
          aria-label="Context window used"
          aria-valuetext={`${percent.toFixed(1)}% used`}
          title={`${percent.toFixed(1)}% used`}
          value={Math.min(100, percent)}
        />
        <span>{percent.toFixed(1)}%</span>
      </div>
    );
  }
  if (!metrics)
    return (
      <div>
        <p className="my-1 text-xs text-muted-foreground">
          {compacted
            ? "Context refreshed. Usage updates after the next reply."
            : "Context not measured yet. Send a message to collect usage."}
        </p>
        {conversation && (
          <ContextActions key={conversation.id} conversation={conversation} />
        )}
      </div>
    );
  return (
    <div>
      <div
        className="mb-2 flex justify-between gap-2 text-sm tabular-nums"
        aria-label={
          used === null
            ? "Context usage unavailable"
            : `Context usage: ${used} tokens${limit ? ` of ${limit}` : ""}`
        }
      >
        <span>
          {used === null
            ? "Context unavailable"
            : limit
              ? `${((used / limit) * 100).toFixed(1)}% used`
              : estimated
                ? "Estimated context"
                : scaled === true
                  ? "Context used"
                  : "Recorded context"}
        </span>
        <span className="text-muted-foreground">
          {used === null
            ? "—"
            : `${amount(used)}${limit ? ` / ${compact(limit)}` : " tokens"}`}
        </span>
      </div>
      {limit && used !== null && (
        <div
          className="mb-2 flex h-2 gap-px overflow-hidden rounded-sm bg-border"
          role="meter"
          aria-label={
            estimated ? "Estimated context window used" : "Context window used"
          }
          aria-valuemin={0}
          aria-valuemax={limit}
          aria-valuenow={Math.min(used, limit)}
          aria-valuetext={`${estimated ? "Approximately " : ""}${used.toLocaleString()} of ${limit.toLocaleString()} tokens used`}
        >
          {meterRows
            .filter((part) => part.tokens > 0)
            .map((part) => (
              <i
                key={part.label}
                title={`${part.label}: ${amount(part.tokens, hasParts || estimated)}`}
                className="swatch h-full flex-none"
                style={
                  {
                    width: `${(part.tokens / Math.max(limit, sum, used)) * 100}%`,
                    "--swatch": part.color,
                  } as CSSProperties
                }
              />
            ))}
        </div>
      )}
      {developerMode && (
        <p className="my-1 flex justify-between text-xs text-muted-foreground">
          <span>{used !== null ? "Estimate" : ""}</span>
          <span aria-label="Prompt caching">
            {cacheRate === null
              ? "Unavailable"
              : `${cacheRate.toFixed(1)}% cached`}
          </span>
        </p>
      )}
      {used !== null && !limit && (
        <p className="my-1 text-xs text-muted-foreground">
          Window limit unavailable
        </p>
      )}
      {developerMode &&
        rows.map((part) => (
          <div
            className="grid grid-cols-[8px_minmax(0,1fr)_42px_42px] items-center gap-1 text-xs leading-5 tabular-nums"
            key={part.label}
          >
            <i
              className="swatch size-2 rounded-sm"
              style={{ "--swatch": part.color } as CSSProperties}
              aria-hidden="true"
            />
            <span>{part.label}</span>
            <span className="text-right text-muted-foreground">
              {amount(part.tokens, hasParts || estimated)}
            </span>
            <span className="text-right">
              {limit
                ? `${hasParts || estimated ? "≈" : ""}${((part.tokens / limit) * 100).toFixed(1)}%`
                : "—"}
            </span>
          </div>
        ))}
      {developerMode && free !== null && (
        <div className="grid grid-cols-[8px_minmax(0,1fr)_42px_42px] items-center gap-1 text-xs leading-5 text-muted-foreground tabular-nums">
          <i className="size-2 rounded-sm bg-border" aria-hidden="true" />
          <span>Free space</span>
          <span className="text-right text-muted-foreground">
            {amount(free)}
          </span>
          <span className="text-right">
            {estimated ? "≈" : ""}
            {((free / limit!) * 100).toFixed(1)}%
          </span>
        </div>
      )}
      {conversation && (
        <ContextActions
          key={`${conversation.id}:${metrics.measuredAt ?? ""}`}
          conversation={conversation}
          usedFraction={used !== null && limit ? used / limit : null}
        >
          {developerMode && traceId && span && (
            <ContextDetails
              key={span.spanId}
              traceId={traceId}
              spanId={span.spanId}
              model={span.model}
              excerpt={span.inputExcerpt}
            />
          )}
        </ContextActions>
      )}
      {developerMode && !hasParts && trace.isFetching && (
        <p className="my-1 text-xs text-muted-foreground">
          Loading usage breakdown…
        </p>
      )}
      {developerMode && trace.isError && (
        <Button variant="ghost" size="xs" onClick={() => void trace.refetch()}>
          Retry breakdown
        </Button>
      )}
    </div>
  );
}
