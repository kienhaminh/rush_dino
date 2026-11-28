import { useEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { QuietIcon } from "@/components/QuietIcon";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import { cost, duration } from "./traceFormat";
import {
  SpanDetails,
  TraceStatus,
  type Span,
  type SpanFilter,
  type Trace,
  type TraceNode,
} from "./TraceSpanDetails";

export function TraceView({
  trace,
  filter,
  onFilterChange,
}: {
  trace: Trace;
  filter: SpanFilter;
  onFilterChange: (filter: SpanFilter) => void;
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
      <div className="flex min-h-0 min-w-0 flex-col max-md:flex-none">
        {root && (
          <div className="border-b border-border px-4 py-3">
            <div className="flex items-center gap-2">
              <TraceStatus status={root.status} />
              <h3 className="min-w-0 truncate text-lg font-semibold">
                {root.name}
              </h3>
              <span className="text-xs text-muted-foreground">{root.kind}</span>
            </div>
            <p className="mt-2 font-mono text-xs leading-normal text-muted-foreground">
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
            {failure && (
              <button
                type="button"
                className="trace-failure-link mt-2 text-left text-sm text-destructive hover:underline"
                onClick={jumpToFailure}
              >
                Failed at {failure.kind} “{failure.name}” ·{" "}
                {failure.failureClass ?? failure.status}
              </button>
            )}
          </div>
        )}
        <div className="min-h-0 min-w-0 flex-1 overflow-hidden max-md:flex-none">
          <ScrollArea
            className="size-full"
            viewportProps={{
              "aria-label": "Trace spans",
              className: "h-full min-h-0 p-3 max-md:h-auto",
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
              <p className="p-5 text-sm text-muted-foreground">
                No spans match. Try another span filter.
              </p>
            )}
          </ScrollArea>
        </div>
      </div>
      {selected && (
        <div className="h-full min-h-0 min-w-0 overflow-hidden border-l border-border bg-popover max-md:h-auto max-md:flex-none max-md:border-t max-md:border-l-0">
          <ScrollArea
            className="size-full"
            viewportProps={{
              "aria-label": "Span details",
              className: "h-full min-h-0 min-w-0 p-5 max-md:h-auto",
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
