import { useEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { useQuery } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { request, segment } from "@/lib/http";
import { cn } from "@/lib/utils";
import "./MessageTrace.css";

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
  workflowId: string | null;
  nodeAttemptId: string | null;
  cronJobId: string | null;
  projectId: string | null;
  epochId: string | null;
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
  linkedTraces?: { traceId: string; status: string; costMicroUsd: number }[];
};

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
const filters: [SpanFilter, string][] = [
  ["all", "All spans"],
  ["failures", "Failures"],
  ["llm", "LLM calls"],
  ["tools", "Tool calls"],
];

function MessageTrace({
  traceId,
  onClose,
}: {
  traceId: string;
  onClose: () => void;
}) {
  const [currentTraceId, setTraceId] = useState(traceId);
  const [filter, setFilter] = useState<SpanFilter>("all");
  const [scope, setScope] = useState("conversation");
  const [status, setStatus] = useState("");
  const [time, setTime] = useState("");
  const [offset, setOffset] = useState(0);
  const [openedAt] = useState(() => Date.now());
  const query = useQuery({
    queryKey: ["message-trace", currentTraceId],
    queryFn: ({ signal }) =>
      request<Trace>(`/api/traces/${segment(currentTraceId)}`, { signal }),
    refetchInterval: (query) =>
      query.state.data?.spans.some(
        (span) => span.status === "running" || !span.endedAt,
      )
        ? 2000
        : 5000,
  });
  const recent = useQuery({
    queryKey: ["recent-traces", scope, status, time, offset, openedAt],
    queryFn: ({ signal }) => {
      const params = new URLSearchParams({
        limit: "50",
        offset: String(offset),
      });
      if (scope === "conversation") params.set("conversationId", "desktop");
      if (status) params.set("status", status);
      if (time)
        params.set(
          "from",
          new Date(openedAt - Number(time) * 86400000).toISOString(),
        );
      return request<{ items: TraceRoot[]; total: number }>(
        `/api/traces?${params}`,
        { signal },
      );
    },
    refetchInterval: 5000,
  });
  const trace = query.data;
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent size="xl" layout="panel" showCloseButton={false}>
        <div className="trace-toolbar">
          <DialogHeader>
            <DialogTitle>Trace</DialogTitle>
          </DialogHeader>
          <div className="trace-id flex-1">
            <DialogDescription>{currentTraceId}</DialogDescription>
          </div>
          <div className="trace-toolbar-actions">
            {currentTraceId !== traceId && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setTraceId(traceId)}
              >
                Back to original trace
              </Button>
            )}
            <div
              className="trace-segments"
              role="group"
              aria-label="Filter spans"
            >
              {filters.map(([value, label]) => (
                <button
                  type="button"
                  key={value}
                  aria-pressed={filter === value}
                  onClick={() => setFilter(value)}
                >
                  {label}
                </button>
              ))}
            </div>
            <Button
              variant="ghost"
              size="icon-sm"
              aria-label="Refresh traces"
              disabled={query.isFetching || recent.isFetching}
              onClick={() => {
                void query.refetch();
                void recent.refetch();
              }}
            >
              <QuietIcon name="refresh" />
            </Button>
            <Button
              variant="ghost"
              size="sm"
              aria-label="Close message trace"
              onClick={onClose}
            >
              Done
            </Button>
          </div>
        </div>
        <div className="trace-browser-scroll">
          <ScrollArea
            className="size-full"
            viewportProps={{
              "aria-label": "Trace browser",
              className: "trace-browser",
              role: "region",
            }}
          >
            <aside className="trace-recent" aria-label="Recent traces">
              <div className="trace-list-filters">
                <h3>
                  Recent traces <span>{recent.data?.total ?? ""}</span>
                </h3>
                <label className="sr-only" htmlFor="trace-scope">
                  Trace scope
                </label>
                <Select
                  items={[
                    {
                      value: "conversation",
                      label: "This conversation (desktop)",
                    },
                    { value: "all", label: "All traces" },
                  ]}
                  value={scope}
                  onValueChange={(value) => {
                    if (value != null) {
                      setScope(value);
                      setOffset(0);
                    }
                  }}
                >
                  <SelectTrigger size="sm" id="trace-scope" className="w-full">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent align="start" alignItemWithTrigger={false}>
                    <SelectGroup>
                      {[
                        {
                          value: "conversation",
                          label: "This conversation (desktop)",
                        },
                        { value: "all", label: "All traces" },
                      ].map((option) => (
                        <SelectItem key={option.value} value={option.value}>
                          {option.label}
                        </SelectItem>
                      ))}
                    </SelectGroup>
                  </SelectContent>
                </Select>
                <div className="trace-filter-pair">
                  <Select
                    items={[
                      { value: "", label: "Any status" },
                      { value: "error", label: "Errors" },
                      { value: "running", label: "Running" },
                      { value: "ok", label: "OK" },
                    ]}
                    value={status}
                    onValueChange={(value) => {
                      setStatus(value ?? "");
                      setOffset(0);
                    }}
                  >
                    <SelectTrigger
                      size="sm"
                      aria-label="Trace status"
                      className="min-w-0 flex-1"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent align="start" alignItemWithTrigger={false}>
                      <SelectGroup>
                        {[
                          { value: "", label: "Any status" },
                          { value: "error", label: "Errors" },
                          { value: "running", label: "Running" },
                          { value: "ok", label: "OK" },
                        ].map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
                  <Select
                    items={[
                      { value: "", label: "Any time" },
                      { value: "1", label: "24 hours" },
                      { value: "7", label: "7 days" },
                    ]}
                    value={time}
                    onValueChange={(value) => {
                      setTime(value ?? "");
                      setOffset(0);
                    }}
                  >
                    <SelectTrigger
                      size="sm"
                      aria-label="Trace time"
                      className="min-w-0 flex-1"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent align="start" alignItemWithTrigger={false}>
                      <SelectGroup>
                        {[
                          { value: "", label: "Any time" },
                          { value: "1", label: "24 hours" },
                          { value: "7", label: "7 days" },
                        ].map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
                </div>
              </div>
              <div className="trace-history-scroll">
                <ScrollArea
                  className="size-full"
                  viewportProps={{
                    "aria-label": "Trace history results",
                    className: "trace-history-list",
                    role: "region",
                  }}
                >
                  <AsyncContent
                    pending={recent.isPending}
                    error={recent.error}
                    retry={recent.refetch}
                  >
                    {recent.data?.items.map((item) => (
                      <TraceHistoryRow
                        key={item.traceId}
                        item={item}
                        pressed={currentTraceId === item.traceId}
                        onSelect={() => setTraceId(item.traceId)}
                      />
                    ))}
                    {recent.data?.items.length === 0 && (
                      <p className="trace-empty">No traces match</p>
                    )}
                  </AsyncContent>
                </ScrollArea>
              </div>
              {recent.data && recent.data.total > 50 && (
                <div className="trace-pagination">
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={offset === 0}
                    onClick={() => setOffset(Math.max(0, offset - 50))}
                  >
                    Previous
                  </Button>
                  <span>
                    {offset + 1}–{Math.min(offset + 50, recent.data.total)}
                  </span>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={offset + 50 >= recent.data.total}
                    onClick={() => setOffset(offset + 50)}
                  >
                    Next
                  </Button>
                </div>
              )}
            </aside>
            <AsyncContent
              pending={query.isPending}
              error={query.error}
              retry={query.refetch}
            >
              {trace && (
                <TraceView
                  key={currentTraceId}
                  trace={trace}
                  filter={filter}
                  onFilterChange={setFilter}
                  onSelectTrace={setTraceId}
                />
              )}
            </AsyncContent>
          </ScrollArea>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function TraceView({
  trace,
  filter,
  onFilterChange,
  onSelectTrace,
}: {
  trace: Trace;
  filter: SpanFilter;
  onFilterChange: (filter: SpanFilter) => void;
  onSelectTrace?: (traceId: string) => void;
}) {
  const [selectedId, select] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  let failedNode = trace.root?.span.status === "error" ? trace.root : undefined;
  const visited = new Set<string>();
  while (failedNode && !visited.has(failedNode.span.spanId)) {
    visited.add(failedNode.span.spanId);
    const cause = failedNode.span.attributes?.causedBySpanId;
    const child: TraceNode | undefined =
      failedNode.children.find((node) => node.span.spanId === cause) ??
      failedNode.children.find((node) => node.span.status === "error");
    if (!child) break;
    failedNode = child;
  }
  const failure = failedNode?.span;
  const selected =
    trace.spans.find((span) => span.spanId === selectedId) ??
    failure ??
    trace.root?.span ??
    trace.spans[0];
  const selectedRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    selectedRef.current?.scrollIntoView({ block: "nearest" });
  }, [selected?.spanId, filter, collapsed]);
  const llm = trace.spans.filter((span) => span.kind === "llm_call");
  const root = trace.root?.span;
  const sum = (key: "promptTokens" | "completionTokens" | "costMicroUsd") =>
    llm.some((span) => span[key] != null)
      ? llm.reduce((total, span) => total + (span[key] ?? 0), 0)
      : null;
  const failurePath = new Set<string>();
  let ancestor = failure;
  while (ancestor && !failurePath.has(ancestor.spanId)) {
    failurePath.add(ancestor.spanId);
    ancestor = trace.spans.find(
      (span) => span.spanId === ancestor?.parentSpanId,
    );
  }
  const rows: { span: Span; depth: number; children: boolean }[] = [];
  const walk = (node: TraceNode, depth: number) => {
    rows.push({ span: node.span, depth, children: node.children.length > 0 });
    if (!collapsed.has(node.span.spanId))
      node.children.forEach((child) => walk(child, depth + 1));
  };
  if (filter === "all" && trace.root) walk(trace.root, 0);
  else
    trace.spans
      .filter(
        (span) =>
          filter === "all" ||
          (filter === "failures"
            ? span.status === "error" || span.failureClass
            : span.kind === (filter === "llm" ? "llm_call" : "tool_call")),
      )
      .forEach((span) => rows.push({ span, depth: 0, children: false }));
  const started = root ? Date.parse(root.startedAt) : 0;
  const extent = Math.max(
    1,
    root?.durationMs ?? 0,
    ...trace.spans.map(
      (span) => Date.parse(span.startedAt) - started + (span.durationMs ?? 0),
    ),
  );
  const jumpToFailure = () => {
    if (failure) {
      select(failure.spanId);
      onFilterChange("all");
      setCollapsed(new Set());
    }
  };
  return (
    <>
      <div className="trace-main">
        {root && (
          <div className="trace-summary">
            <div>
              <TraceStatus status={root.status} />
              <h3>{root.name}</h3>
              <span>{root.kind}</span>
            </div>
            <p>
              {new Date(root.startedAt).toLocaleString()} ·{" "}
              {root.durationMs == null ? "—" : duration(root.durationMs)} ·{" "}
              {trace?.spans.length} spans · {llm.length} LLM calls
              {sum("promptTokens") != null
                ? ` · ${sum("promptTokens")?.toLocaleString()} in / ${sum("completionTokens")?.toLocaleString() ?? "—"} out`
                : ""}
              {sum("costMicroUsd") != null
                ? ` · ${cost(sum("costMicroUsd")!)}`
                : ""}
            </p>
            {!!trace.linkedTraces?.length && onSelectTrace && (
              <section>
                <p>Background knowledge extraction</p>
                {trace.linkedTraces.map((linked, index) => (
                  <Button
                    variant="ghost"
                    size="sm"
                    key={linked.traceId}
                    onClick={() => onSelectTrace(linked.traceId)}
                  >
                    Extraction {index + 1} · {linked.status} ·{" "}
                    {cost(linked.costMicroUsd)}
                  </Button>
                ))}
              </section>
            )}
            {failure && (
              <button
                type="button"
                className="trace-failure-link"
                onClick={jumpToFailure}
              >
                Failed at {failure.kind} “{failure.name}” ·{" "}
                {failure.failureClass ?? failure.status}
              </button>
            )}
          </div>
        )}
        <div className="trace-tree-scroll">
          <ScrollArea
            className="size-full"
            viewportProps={{
              "aria-label": "Trace spans",
              className: "trace-tree",
              role: "region",
            }}
          >
            {rows.map(({ span, depth, children }) => {
              const left = Math.max(
                0,
                Math.min(
                  100,
                  ((Date.parse(span.startedAt) - started) / extent) * 100,
                ),
              );
              const width = Math.max(
                0.8,
                Math.min(
                  100 - left,
                  span.durationMs == null
                    ? 100 - left
                    : (span.durationMs / extent) * 100,
                ),
              );
              return (
                <div
                  className={cn(
                    "trace-span-row",
                    failurePath.has(span.spanId) && "failure-path",
                    span.status === "running" && "running",
                  )}
                  key={span.spanId}
                  style={{ "--depth": Math.min(depth, 12) } as CSSProperties}
                >
                  <span className="trace-collapse">
                    {children && (
                      <button
                        type="button"
                        aria-label={`${collapsed.has(span.spanId) ? "Expand" : "Collapse"} ${span.name}`}
                        aria-expanded={!collapsed.has(span.spanId)}
                        onClick={() =>
                          setCollapsed((previous) => {
                            const next = new Set(previous);
                            if (next.has(span.spanId)) next.delete(span.spanId);
                            else next.add(span.spanId);
                            return next;
                          })
                        }
                      >
                        <QuietIcon
                          name="chevD"
                          style={{
                            transform: collapsed.has(span.spanId)
                              ? "rotate(-90deg)"
                              : undefined,
                          }}
                        />
                      </button>
                    )}
                  </span>
                  <button
                    type="button"
                    ref={
                      selected?.spanId === span.spanId ? selectedRef : undefined
                    }
                    className="trace-span-select"
                    aria-pressed={selected?.spanId === span.spanId}
                    onClick={() => select(span.spanId)}
                    title={span.name}
                  >
                    <QuietIcon
                      name={
                        span.kind === "llm_call"
                          ? "chip"
                          : span.kind === "tool_call"
                            ? "settings"
                            : "trace"
                      }
                    />
                    <span className="trace-span-name">{span.name}</span>
                    {failure?.spanId === span.spanId && (
                      <span className="trace-root-cause">root cause</span>
                    )}
                    {span.failureClass ? (
                      <TraceStatus status="error" label={span.failureClass} />
                    ) : span.status === "running" ? (
                      <TraceStatus status={span.status} />
                    ) : null}
                    <span className="trace-span-tokens">
                      {span.promptTokens != null
                        ? `${span.promptTokens.toLocaleString()} / ${span.completionTokens?.toLocaleString() ?? "—"}`
                        : ""}
                    </span>
                    <span
                      className="trace-waterfall"
                      aria-label={`Timing: ${span.durationMs == null ? (span.status === "running" ? "running" : "unavailable") : duration(span.durationMs)}`}
                    >
                      <i style={{ left: `${left}%`, width: `${width}%` }} />
                    </span>
                    <span className="trace-duration">
                      {span.durationMs == null
                        ? "—"
                        : duration(span.durationMs)}
                    </span>
                  </button>
                </div>
              );
            })}
            {rows.length === 0 && (
              <p className="trace-empty">
                No spans match. Try another span filter.
              </p>
            )}
          </ScrollArea>
        </div>
      </div>
      {selected && (
        <div className="trace-details-scroll">
          <ScrollArea
            className="size-full"
            viewportProps={{
              "aria-label": "Span details",
              className: "trace-details",
              role: "region",
            }}
          >
            <SpanDetails
              span={selected}
              rootCause={selected.spanId === failure?.spanId}
            />
          </ScrollArea>
        </div>
      )}
    </>
  );
}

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
function cost(microUsd: number) {
  return `$${(microUsd / 1_000_000).toFixed(6)}`;
}

function duration(ms: number) {
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`;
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
        ["Workflow", span.workflowId],
        ["Node attempt", span.nodeAttemptId],
        ["Cron job", span.cronJobId],
        ["Project", span.projectId],
        ["Agent", span.agentId],
        ["Epoch", span.epochId],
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
