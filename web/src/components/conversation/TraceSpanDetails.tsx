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
      className="trace-history-row"
      aria-pressed={pressed}
      onClick={onSelect}
    >
      <span className="trace-history-title">
        <TraceStatus status={item.status} />
        <b>{item.name}</b>
      </span>
      {item.failureClass && (
        <span className="trace-failure">{item.failureClass}</span>
      )}
      <small>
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
    <section className="trace-details-content">
      <div className={rootCause ? "trace-failure" : "trace-detail-kind"}>
        {span.kind}
        {rootCause ? " · root cause" : ""}
      </div>
      <h3>{span.name}</h3>
      <div className="trace-detail-status">
        <TraceStatus status={span.status} />
        {span.failureClass && (
          <span className="trace-failure">{span.failureClass}</span>
        )}
      </div>
      {sections.map(([title, fields]) => {
        const values = fields.filter(
          ([, value]) => value != null && value !== "",
        );
        return values.length > 0 ? (
          <div className="trace-detail-section" key={title}>
            <h4>{title}</h4>
            <dl>
              {values.map(([label, value]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd title={String(value)}>{value}</dd>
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
          <div className="trace-detail-section" key={label}>
            <h4>{label}</h4>
            <pre>{value}</pre>
          </div>
        ) : null,
      )}
    </section>
  );
}
