import {
  cost,
  duration,
  type Span,
  type SpanFilter,
  type Trace,
  type TraceNode,
  type TraceRoot,
} from "./traceFormat";

export type { Span, SpanFilter, Trace, TraceNode, TraceRoot };

export function TraceHistoryRow({
  item,
  pressed,
  onSelect,
}: {
  item: TraceRoot;
  pressed: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      className="flex w-full flex-col gap-1 rounded-xl px-3 py-2 text-left hover:bg-muted aria-[pressed=true]:bg-muted"
      aria-pressed={pressed}
      onClick={onSelect}
    >
      <span className="flex items-center gap-2">
        <TraceStatus status={item.status} />
        <b className="truncate text-sm font-medium">{item.name}</b>
      </span>
      {item.failureClass && (
        <span className="text-destructive">{item.failureClass}</span>
      )}
      <small className="font-mono text-xs text-muted-foreground">
        {new Date(item.startedAt).toLocaleString()} ·{" "}
        {item.durationMs == null ? "—" : duration(item.durationMs)} ·{" "}
        {item.spanCount} spans
        {item.costMicroUsd != null ? ` · ${cost(item.costMicroUsd)}` : ""}
      </small>
    </button>
  );
}

export function TraceStatus({
  status,
  label,
}: {
  status: string;
  label?: string;
}) {
  return (
    <span className={`trace-status trace-status-${status}`}>
      {label ?? status}
    </span>
  );
}

export function SpanDetails({
  span,
  rootCause,
}: {
  span: Span;
  rootCause: boolean;
}) {
  const sections: [string, [string, string | number | null | undefined][]][] = [
    [
      "Timing",
      [
        ["Started", span.startedAt],
        ["Ended", span.endedAt ?? "—"],
        ["Duration", span.durationMs == null ? "—" : duration(span.durationMs)],
      ],
    ],
    [
      "Model",
      [
        ["Provider", span.provider],
        ["Model", span.model],
        ["Auth", span.authMethod],
        ["Prompt tokens", span.promptTokens],
        ["Completion tokens", span.completionTokens],
        ["Cache read", span.cacheReadTokens],
        ["Cache write", span.cacheWriteTokens],
        ["Cost", span.costMicroUsd == null ? null : cost(span.costMicroUsd)],
      ],
    ],
    [
      "Attribution",
      [
        ["Conversation", span.conversationId],
        ["Agent", span.agentId],
        ["Span", span.spanId],
        ["Retention", span.retentionPin ? "Pinned" : null],
      ],
    ],
  ];
  return (
    <section className="space-y-4">
      <div
        className={
          rootCause
            ? "font-mono text-xs font-semibold tracking-wider text-destructive uppercase"
            : "font-mono text-xs font-semibold tracking-wider uppercase"
        }
      >
        {span.kind}
        {rootCause ? " · root cause" : ""}
      </div>
      <h3 className="mt-4 text-xl font-semibold break-words">{span.name}</h3>
      <div className="flex items-center gap-2">
        <TraceStatus status={span.status} />
        {span.failureClass && (
          <span className="trace-failure text-destructive">
            {span.failureClass}
          </span>
        )}
      </div>
      {sections.map(([title, fields]) => {
        const values = fields.filter(
          ([, value]) => value != null && value !== "",
        );
        return values.length > 0 ? (
          <div key={title}>
            <h4 className="mb-1 text-sm font-semibold text-muted-foreground">
              {title}
            </h4>
            <dl>
              {values.map(([label, value]) => (
                <div
                  key={label}
                  className="grid grid-cols-[118px_minmax(0,1fr)] gap-2 font-mono text-xs leading-normal"
                >
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="break-words" title={String(value)}>
                    {value}
                  </dd>
                </div>
              ))}
            </dl>
          </div>
        ) : null;
      })}
      {[
        ["Input", span.inputExcerpt],
        ["Output", span.outputExcerpt],
        [
          "Attributes",
          span.attributes && Object.keys(span.attributes).length
            ? JSON.stringify(span.attributes, null, 2)
            : null,
        ],
      ].map(([label, value]) =>
        value ? (
          <div key={label}>
            <h4 className="mb-1 text-sm font-semibold text-muted-foreground">
              {label}
            </h4>
            <pre className="m-0 rounded-lg border border-border p-2 font-mono text-xs leading-normal whitespace-pre-wrap break-words">
              {value}
            </pre>
          </div>
        ) : null,
      )}
    </section>
  );
}
