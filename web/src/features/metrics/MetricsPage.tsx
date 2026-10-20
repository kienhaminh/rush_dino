import { useIsFetching, useQuery, useQueryClient } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Button } from "@/components/ui/button";
import { QuietIcon } from "@/components/QuietIcon";
import { metricsApi } from "./api";
import type { MetricsRange } from "./api";
import { MetricsOverview } from "./MetricsOverview";
import {
  BreakdownPanel,
  ComparePanel,
  BottlenecksPanel,
} from "./MetricAnalysis";
import { MetricsEpochs } from "./MetricsEpochs";
import { messageOf } from "@/lib/http";
import "./metrics.css";
const tabs = [
  "Overview",
  "Breakdown",
  "Compare",
  "Bottlenecks",
  "Epochs",
] as const;
export function MetricsPage() {
  const [params, setParams] = useSearchParams();
  const selected = params.get("tab") || "overview";
  const tab =
    tabs.find((t) => t.toLowerCase() === selected)?.toLowerCase() || "overview";
  const range: MetricsRange =
    params.get("range") === "24h"
      ? "24h"
      : params.get("range") === "30d"
        ? "30d"
        : "7d";
  const client = useQueryClient();
  const fetching = useIsFetching({ queryKey: ["metrics"] }) > 0;
  const q = useQuery({
    queryKey: ["metrics", "overview", range],
    queryFn: ({ signal }) => metricsApi.overview(range, signal),
    enabled: tab !== "epochs",
    staleTime: 30_000,
    placeholderData: (previous) => previous,
  });
  const setFilter = (key: string, value: string) =>
    setParams(
      (p) => {
        p.set(key, value);
        return p;
      },
      { replace: true },
    );
  const refresh = () =>
    void client.invalidateQueries({ queryKey: ["metrics"] });
  return (
    <Tabs
      value={tab}
      onValueChange={(v) => setFilter("tab", String(v))}
      className="metrics-page min-h-0 flex-1 gap-0"
      aria-label="Metrics"
    >
      <div className="metrics-bar">
        <TabsList aria-label="Metrics views">
          {tabs.map((t) => (
            <TabsTrigger value={t.toLowerCase()} key={t}>
              {t}
            </TabsTrigger>
          ))}
        </TabsList>
        <div className="metrics-bar-actions">
          {tab === "epochs" ? (
            <span className="metrics-muted">All history</span>
          ) : (
            <ToggleGroup
              multiple={false}
              value={[range]}
              onValueChange={(v) => {
                if (v[0]) setFilter("range", v[0]);
              }}
              size="sm"
              variant="segmented"
              spacing={0.5}
              aria-label="Metrics time range"
            >
              {["24h", "7d", "30d"].map((r) => (
                <ToggleGroupItem value={r} key={r} aria-label={`Last ${r}`}>
                  {r}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
          )}
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Refresh metrics"
            aria-busy={fetching}
            onClick={refresh}
          >
            <QuietIcon
              name="refresh"
              className={fetching ? "animate-spin" : undefined}
            />
          </Button>
        </div>
      </div>
      <ScrollArea
        className="min-h-0 flex-1 overflow-hidden"
        viewportProps={{
          role: "region",
          "aria-label": "Metrics content",
          tabIndex: 0,
        }}
      >
        <div className="metrics-body">
          {tab !== "epochs" && q.isPending && (
            <p role="status">Loading metrics…</p>
          )}
          {tab !== "epochs" && q.isError && (
            <div role="alert">
              <h2>Unable to load metrics</h2>
              <p className="metrics-muted">{messageOf(q.error)}</p>
              <Button
                variant="outline"
                size="sm"
                onClick={() => void q.refetch()}
              >
                Try again
              </Button>
            </div>
          )}
          {q.data && !q.isError && (
            <>
              <p className="sr-only">
                {tab !== "epochs" && (
                  <>Metrics since {new Date(q.data.since).toLocaleString()}</>
                )}
              </p>
              <TabsContent value="overview" keepMounted>
                <MetricsOverview
                  data={q.data}
                  range={range}
                  active={tab === "overview" && !q.isPlaceholderData}
                />
              </TabsContent>
              <TabsContent value="breakdown" keepMounted>
                <BreakdownPanel
                  from={q.data.since}
                  range={range}
                  active={tab === "breakdown" && !q.isPlaceholderData}
                />
              </TabsContent>
              <TabsContent value="compare" keepMounted>
                <ComparePanel
                  from={q.data.since}
                  range={range}
                  active={tab === "compare" && !q.isPlaceholderData}
                />
              </TabsContent>
              <TabsContent value="bottlenecks" keepMounted>
                <BottlenecksPanel
                  from={q.data.since}
                  range={range}
                  active={tab === "bottlenecks" && !q.isPlaceholderData}
                />
              </TabsContent>
            </>
          )}
          <TabsContent value="epochs" keepMounted>
            <MetricsEpochs active={tab === "epochs"} />
          </TabsContent>
        </div>
      </ScrollArea>
    </Tabs>
  );
}
