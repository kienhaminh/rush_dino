import { useQuery } from "@tanstack/react-query";
import { request, segment } from "@/lib/http";
import { Button } from "@/components/ui/button";
import type { Conversation } from "./api";

type Span = {
  kind: string;
  model: string | null;
  provider: string | null;
  conversationId: string | null;
  promptTokens: number | null;
  startedAt: string;
  attributes: {
    promptBreakdown?: Record<string, unknown>;
    breakdownScaled?: boolean;
  } | null;
};
const compact = (n: number) =>
  new Intl.NumberFormat(undefined, {
    notation: "compact",
    maximumFractionDigits: 1,
  }).format(n);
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

export function ContextWindow({
  conversation,
  enabled,
}: {
  conversation?: Conversation;
  enabled: boolean;
}) {
  const metrics = conversation?.latestMetrics;
  const used = metrics
    ? Math.max(0, metrics.contextTokens ?? metrics.promptTokens)
    : null;
  const limit =
    metrics?.limitTokens && metrics.limitTokens > 0
      ? metrics.limitTokens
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
  const span = trace.data?.spans
    .filter(
      (item) =>
        item.kind === "llm_call" &&
        item.conversationId === conversation?.id &&
        item.model === metrics?.model &&
        item.provider === metrics?.provider &&
        item.promptTokens === metrics?.promptTokens,
    )
    .sort((a, b) => b.startedAt.localeCompare(a.startedAt))[0];
  const breakdown = span?.attributes?.promptBreakdown;
  const parts = keys.map((key, index) => {
    const raw =
      key === "toolDefinitions"
        ? (breakdown?.[key] as { total?: unknown } | undefined)?.total
        : breakdown?.[key];
    return {
      label: labels[index],
      tokens:
        typeof raw === "number" && Number.isFinite(raw) && raw >= 0
          ? raw
          : null,
      color: `var(--context-series-${index + 1})`,
    };
  });
  const sum = parts.reduce((total, part) => total + (part.tokens ?? 0), 0);
  const hasParts =
    span?.attributes?.breakdownScaled === true &&
    parts.every((part) => part.tokens !== null) &&
    sum === metrics?.promptTokens &&
    used !== null &&
    sum <= used;
  const rows = hasParts
    ? [
        ...parts.map((part) => ({ ...part, tokens: part.tokens! })),
        ...(used! > sum
          ? [
              {
                label: "Other context",
                tokens: used! - sum,
                color: "var(--context-series-8)",
              },
            ]
          : []),
      ]
    : used !== null
      ? [
          {
            label: "Used context",
            tokens: used,
            color: "var(--context-series-1)",
          },
        ]
      : [];
  if (used === null)
    return (
      <p className="runtime-note">
        Context not measured yet. Send a message to collect usage.
      </p>
    );
  const free = limit ? Math.max(0, limit - used) : null;
  return (
    <div className="context-window">
      <div
        className="context-total"
        aria-label={`Context usage: ${used} tokens${limit ? ` of ${limit}` : ""}`}
      >
        <span>
          {limit
            ? `${((used / limit) * 100).toFixed(1)}% used`
            : "Measured usage"}
        </span>
        <span>
          {compact(used)}
          {limit ? ` / ${compact(limit)}` : " tokens"}
        </span>
      </div>
      {limit && (
        <div
          className="context-meter"
          role="meter"
          aria-label="Context window used"
          aria-valuemin={0}
          aria-valuemax={limit}
          aria-valuenow={Math.min(used, limit)}
          aria-valuetext={`${used.toLocaleString()} of ${limit.toLocaleString()} tokens used`}
        >
          {rows.map((part) => (
            <i
              key={part.label}
              style={{
                width: `${Math.min(100, (part.tokens / Math.max(limit, used)) * 100)}%`,
                background: part.color,
              }}
            />
          ))}
        </div>
      )}
      {rows.map((part) => (
        <div className="context-part" key={part.label}>
          <i style={{ background: part.color }} aria-hidden="true" />
          <span>{part.label}</span>
          <span>{compact(part.tokens)}</span>
          <span>
            {limit ? `${((part.tokens / limit) * 100).toFixed(1)}%` : "—"}
          </span>
        </div>
      ))}
      {free !== null && (
        <div className="context-part context-free">
          <i aria-hidden="true" />
          <span>Free space</span>
          <span>{compact(free)}</span>
          <span>{((free / limit!) * 100).toFixed(1)}%</span>
        </div>
      )}
      <p className="runtime-note">
        {hasParts
          ? "Estimated allocation · scaled to reported input."
          : trace.isFetching
            ? "Loading usage breakdown…"
            : "Detailed allocation unavailable for this request."}
      </p>
      {trace.isError && (
        <Button variant="ghost" size="xs" onClick={() => void trace.refetch()}>
          Retry breakdown
        </Button>
      )}
      {metrics?.cacheReadTokens != null && (
        <p className="runtime-note">
          {compact(metrics.cacheReadTokens)} cached tokens included in usage.
        </p>
      )}
    </div>
  );
}
