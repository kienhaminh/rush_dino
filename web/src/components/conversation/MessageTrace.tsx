import { useState } from "react";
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
import { useDeveloperMode } from "@/lib/developerMode";
import {
  SpanDetails,
  TraceHistoryRow,
  TraceStatus,
  type Span,
  type SpanFilter,
  type Trace,
  type TraceNode,
  type TraceRoot,
} from "./TraceSpanDetails";
import { TraceView } from "./TraceView";
import "./MessageTrace.css";

export type { Span, TraceNode, Trace, TraceRoot, SpanFilter };
export { TraceView, TraceHistoryRow, TraceStatus, SpanDetails };

export function MessageTraceButton({ traceId }: { traceId?: string | null }) {
  const [open, setOpen] = useState(false);
  const developerMode = useDeveloperMode();
  if (!traceId || !developerMode) return null;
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

const filters: [SpanFilter, string][] = [
  ["all", "All spans"],
  ["failures", "Failures"],
  ["llm", "LLM calls"],
  ["tools", "Tool calls"],
];

export function MessageTrace({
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
                />
              )}
            </AsyncContent>
          </ScrollArea>
        </div>
      </DialogContent>
    </Dialog>
  );
}
