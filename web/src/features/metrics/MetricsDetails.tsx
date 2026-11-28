import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import { messageOf } from "@/lib/http";
import { metricsApi } from "./api";
import type { MetricsResponse, MetricsRange } from "./api";
import { MetricsSkeleton } from "./MetricsSkeleton";
import { ToolOptimizationCharts } from "./ToolOptimizationCharts";
import { ToolActivityCharts } from "./ToolActivityCharts";
import { MetricChart } from "./MetricChart";
import { compact, number, percent } from "./format";

export function MetricsTools({
  data,
  range,
  active,
}: {
  data: MetricsResponse;
  range: MetricsRange;
  active: boolean;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-8">
      <ToolActivityCharts
        data={data.toolActivity}
        range={range}
        active={active}
      />
      <ToolOptimizationCharts
        data={data.toolOptimization}
        buckets={
          data.toolActivity?.timeline.map((b) => b.bucket) ??
          data.timeline.map((b) => b.bucket)
        }
      />
    </div>
  );
}

export function MetricsCache({
  range,
  active,
}: {
  range: MetricsRange;
  active: boolean;
}) {
  const [conversationId, setConversationId] = useState("");
  const q = useQuery({
    enabled: active,
    queryKey: ["metrics", "prompt-cache", range, conversationId],
    queryFn: ({ signal }) => metricsApi.cache(range, conversationId, signal),
  });
  const d = q.data;
  return (
    <section
      className="metrics-prompt-cache flex min-w-0 flex-col gap-3"
      aria-label="Prompt cache effectiveness"
    >
      <div className="metrics-toolbar">
        <h3>Prompt cache effectiveness</h3>
        {d && d.conversations.length > 0 && (
          <Select
            items={d.conversations.map((c) => ({
              value: c.id,
              label: c.title || "Untitled conversation",
            }))}
            value={d.selectedConversationId ?? null}
            onValueChange={(value) => {
              if (value != null) setConversationId(value);
            }}
          >
            <SelectTrigger
              size="sm"
              variant="secondary"
              aria-label="Prompt cache conversation"
              className="max-w-full"
            >
              <SelectValue placeholder="Select conversation" />
            </SelectTrigger>
            <SelectContent align="start" alignItemWithTrigger={false}>
              <SelectGroup>
                {d.conversations
                  .map((c) => ({
                    value: c.id,
                    label: c.title || "Untitled conversation",
                  }))
                  .map((option) => (
                    <SelectItem key={option.value} value={option.value}>
                      {option.label}
                    </SelectItem>
                  ))}
              </SelectGroup>
            </SelectContent>
          </Select>
        )}
      </div>
      <p className="metrics-muted">
        Provider-reported input per model call. Missing cache reports leave
        gaps; shorter prompts do not count as cache hits.
      </p>
      {q.isPending ? (
        <MetricsSkeleton view="cache" label="Loading prompt cache…" />
      ) : q.isError ? (
        <div role="alert">
          <p>{messageOf(q.error)}</p>
          <Button size="xs" variant="outline" onClick={() => void q.refetch()}>
            Retry prompt cache
          </Button>
        </div>
      ) : (
        d && (
          <>
            <MetricChart
              shadeBetween
              height={230}
              axisSide="left"
              xAxisLabel="Model call in the selected period"
              legendExtra={<>{percent(d.summary.hitRate)} cache hit</>}
              label="Total input and input not read from cache by model call"
              labels={d.points.map((p) => String(p.callIndex))}
              lines
              series={[
                {
                  name: "Total input",
                  color: "var(--muted-foreground)",
                  dashed: true,
                  values: d.points.map((p) => p.promptTokens),
                },
                {
                  name: "Input not read from cache",
                  color: "var(--chart-1)",
                  values: d.points.map((p) => p.uncachedTokens),
                },
              ]}
            />
            {d.points.at(-1) && (
              <p className="metrics-muted font-mono text-xs">
                Call {d.points.at(-1)!.callIndex} · {d.points.at(-1)!.model} ·{" "}
                {compact(d.points.at(-1)!.promptTokens)} input ·{" "}
                {d.points.at(-1)!.cacheReadTokens == null
                  ? "Cache not reported"
                  : `${compact(d.points.at(-1)!.cacheReadTokens!)} cached`}
              </p>
            )}
            <p className="metrics-muted">
              {compact(d.summary.cacheReadTokens)} tokens read from cache ·
              Cache reported for {number(d.summary.reportedCalls)} of{" "}
              {number(d.summary.calls)} measured calls. Cache writes count as
              input not read from cache.
            </p>
            {d.truncated && (
              <p className="metrics-muted">
                Showing the latest 500 calls; summary includes all calls in this
                range.
              </p>
            )}
          </>
        )
      )}
    </section>
  );
}
