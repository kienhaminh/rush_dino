import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { request, segment } from "@/lib/http";

type Span = {
  spanId: string;
  parentSpanId: string | null;
  kind: string;
  name: string;
  status: string;
  provider: string | null;
  model: string | null;
  agentId: string | null;
  failureClass: string | null;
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
type TraceNode = { span: Span; children: TraceNode[] };
type Trace = { traceId: string; root: TraceNode | null; spans: Span[] };

export function MessageTraceButton({ traceId }: { traceId?: string | null }) {
  const [open, setOpen] = useState(false);
  if (!traceId) return null;
  return (
    <>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label="View message trace"
        title="View message trace"
        onClick={() => setOpen(true)}
      >
        <QuietIcon name="trace" />
      </Button>
      {open && (
        <MessageTrace traceId={traceId} onClose={() => setOpen(false)} />
      )}
    </>
  );
}

function MessageTrace({
  traceId,
  onClose,
}: {
  traceId: string;
  onClose: () => void;
}) {
  const [selectedId, select] = useState<string | null>(null);
  const query = useQuery({
    queryKey: ["message-trace", traceId],
    queryFn: ({ signal }) =>
      request<Trace>(`/api/traces/${segment(traceId)}`, { signal }),
    refetchInterval: (query) =>
      query.state.data?.spans.some(
        (span) => span.status === "running" || !span.endedAt,
      )
        ? 2000
        : false,
  });
  const selected =
    query.data?.spans.find((span) => span.spanId === selectedId) ??
    query.data?.root?.span ??
    query.data?.spans[0];
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="flex max-h-[90dvh] flex-col overflow-hidden sm:max-w-4xl"
      >
        <DialogHeader className="flex-row items-start justify-between gap-3">
          <div className="min-w-0">
            <DialogTitle>Message trace</DialogTitle>
            <DialogDescription className="mt-1 break-all">
              {traceId}
            </DialogDescription>
          </div>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label="Close message trace"
            onClick={onClose}
          >
            <QuietIcon name="close" />
          </Button>
        </DialogHeader>
        <AsyncContent
          pending={query.isPending}
          error={query.error}
          retry={query.refetch}
        >
          <div className="grid min-h-0 gap-4 overflow-y-auto md:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
            <nav
              aria-label="Trace spans"
              className="min-w-0 rounded-lg border p-2 md:overflow-y-auto"
            >
              {query.data?.root ? (
                <SpanTree
                  node={query.data.root}
                  selectedId={selected?.spanId}
                  onSelect={select}
                />
              ) : (
                <p className="p-3 text-sm text-muted-foreground">
                  No trace spans available.
                </p>
              )}
            </nav>
            {selected && <SpanDetails span={selected} />}
          </div>
        </AsyncContent>
      </DialogContent>
    </Dialog>
  );
}

function SpanTree({
  node,
  selectedId,
  onSelect,
}: {
  node: TraceNode;
  selectedId?: string;
  onSelect: (id: string) => void;
}) {
  const span = node.span;
  return (
    <div className="min-w-0">
      <button
        type="button"
        aria-pressed={span.spanId === selectedId}
        onClick={() => onSelect(span.spanId)}
        className="flex w-full flex-col gap-1 rounded-md px-2 py-2 text-left text-sm hover:bg-muted aria-pressed:bg-muted"
      >
        <span className="break-words font-medium">{span.name}</span>
        <span className="text-xs text-muted-foreground">
          {span.kind} · {span.status}
          {span.durationMs != null ? ` · ${duration(span.durationMs)}` : ""}
        </span>
      </button>
      {node.children.length > 0 && (
        <div className="ml-3 border-l pl-2">
          {node.children.map((child) => (
            <SpanTree
              key={child.span.spanId}
              node={child}
              selectedId={selectedId}
              onSelect={onSelect}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function duration(ms: number) {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`;
}
function SpanDetails({ span }: { span: Span }) {
  const metrics = [
    ["Status", span.status],
    ["Kind", span.kind],
    ["Agent", span.agentId],
    ["Provider", span.provider],
    ["Model", span.model],
    ["Duration", span.durationMs == null ? null : duration(span.durationMs)],
    ["Input tokens", span.promptTokens?.toLocaleString()],
    ["Output tokens", span.completionTokens?.toLocaleString()],
    ["Cache read", span.cacheReadTokens?.toLocaleString()],
    ["Cache write", span.cacheWriteTokens?.toLocaleString()],
    [
      "Cost",
      span.costMicroUsd == null
        ? null
        : `$${(span.costMicroUsd / 1_000_000).toFixed(6)}`,
    ],
    ["Started", new Date(span.startedAt).toLocaleString()],
    ["Ended", span.endedAt ? new Date(span.endedAt).toLocaleString() : null],
    ["Failure", span.failureClass],
  ];
  return (
    <section
      aria-label="Span details"
      className="min-w-0 space-y-4 md:overflow-y-auto"
    >
      <h3 className="break-words text-sm font-semibold">{span.name}</h3>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-xs">
        {metrics
          .filter(([, value]) => value != null)
          .map(([label, value]) => (
            <div key={label} className="contents">
              <dt className="text-muted-foreground">{label}</dt>
              <dd className="break-words">{value}</dd>
            </div>
          ))}
      </dl>
      {[
        ["Input", span.inputExcerpt],
        ["Output", span.outputExcerpt],
        [
          "Attributes",
          span.attributes ? JSON.stringify(span.attributes, null, 2) : null,
        ],
      ].map(([label, value]) =>
        value ? (
          <div key={label}>
            <h4 className="mb-2 text-xs font-medium">{label}</h4>
            <pre className="max-h-60 overflow-auto whitespace-pre-wrap break-words rounded-md bg-muted p-3 text-xs">
              {value}
            </pre>
          </div>
        ) : null,
      )}
    </section>
  );
}
