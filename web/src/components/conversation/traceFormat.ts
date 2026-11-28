export type Span = {
  spanId: string;
  parentSpanId: string | null;
  kind: string;
  name: string;
  status: string;
  provider: string | null;
  model: string | null;
  agentId: string | null;
  failureClass: string | null;
  conversationId: string | null;
  authMethod: string | null;
  retentionPin: boolean;
  durationMs: number | null;
  promptTokens: number | null;
  completionTokens: number | null;
  cacheReadTokens: number | null;
  cacheWriteTokens: number | null;
  costMicroUsd: number | null;
  startedAt: string;
  endedAt: string | null;
  inputExcerpt: string | null;
  outputExcerpt: string | null;
  attributes: Record<string, unknown> | null;
};

export type TraceNode = { span: Span; children: TraceNode[] };

export type Trace = {
  traceId: string;
  root: TraceNode | null;
  spans: Span[];
};

export type TraceRoot = Pick<
  Span,
  | "status"
  | "name"
  | "kind"
  | "failureClass"
  | "durationMs"
  | "startedAt"
  | "promptTokens"
  | "completionTokens"
  | "costMicroUsd"
> & { traceId: string; spanCount: number };

export type SpanFilter = "all" | "failures" | "llm" | "tools";

export function cost(microUsd: number) {
  return `$${(microUsd / 1_000_000).toFixed(6)}`;
}

export function duration(ms: number) {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`;
}
