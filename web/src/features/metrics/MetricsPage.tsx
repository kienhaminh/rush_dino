import { useEffect, useRef } from "react";
import { useIsFetching, useQuery, useQueryClient } from "@tanstack/react-query";
import { useSearchParams } from "react-router-dom";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ChartVisibility } from "@/components/ui/chart";
import { Button } from "@/components/ui/button";
import { QuietIcon } from "@/components/QuietIcon";
import { PageHeading } from "@/components/PageHeading";
import { metricsApi } from "./api";
import type { MetricsRange } from "./api";
import { MetricsSkeleton } from "./MetricsSkeleton";
import { MetricsOverview } from "./MetricsOverview";
import { MetricsTools, MetricsCache } from "./MetricsDetails";
import {
  BreakdownPanel,
  ComparePanel,
  BottlenecksPanel,
} from "./MetricAnalysis";
import { MetricsEpochs } from "./MetricsEpochs";
import { messageOf } from "@/lib/http";
import { useDeveloperMode } from "../settings/developerMode";
import "./metrics.css";
const tabs = [
  "Overview",
  "Tools",
  "Cache",
  "Breakdown",
  "Compare",
  "Bottlenecks",
  "Epochs",
] as const;
export function MetricsPage() {
  const [params, setParams] = useSearchParams();
  const developerMode = useDeveloperMode();
  // Without Developer mode only Overview shows; a link to another tab opens it.
  const visibleTabs = developerMode ? tabs : tabs.slice(0, 1);
  const selected = params.get("tab") || "overview";
  const tab =
    visibleTabs.find((t) => t.toLowerCase() === selected)?.toLowerCase() ||
    "overview";
  const range: MetricsRange =
    params.get("range") === "24h"
      ? "24h"
      : params.get("range") === "30d"
        ? "30d"
        : "7d";
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    content.current?.scrollTo({ top: 0 });
  }, [tab]);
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
    <div className="metrics-page flex min-h-0 flex-1 flex-col">
      <div className="metrics-heading">
        <PageHeading
          title="Metrics"
          subtitle="Usage, costs, and performance for the selected time range."
        />
      </div>
      <Tabs
        value={tab}
        onValueChange={(v) => setFilter("tab", String(v))}
        spacing="none"
        className="min-h-0 flex-1"
        aria-label="Metrics"
      >
        <div className="metrics-bar">
          {developerMode && (
            <div className="metrics-tabs">
              <TabsList aria-label="Metrics views" wrap>
                {visibleTabs.map((t) => (
                  <TabsTrigger value={t.toLowerCase()} key={t}>
                    {t}
                  </TabsTrigger>
                ))}
              </TabsList>
            </div>
          )}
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
                size={16}
                className={fetching ? "motion-safe:animate-spin" : undefined}
              />
            </Button>
          </div>
        </div>
        <ScrollArea
          className="min-h-0 flex-1 overflow-hidden"
          viewportProps={{
            ref: content,
            role: "region",
            "aria-label": "Metrics content",
            tabIndex: 0,
          }}
        >
          <div className="metrics-body">
            {tab !== "epochs" && q.isPending && <MetricsSkeleton view={tab} />}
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
                  <ChartVisibility visible={tab === "overview"}>
                    <MetricsOverview data={q.data} />
                  </ChartVisibility>
                </TabsContent>
                <TabsContent value="tools" keepMounted>
                  <ChartVisibility visible={tab === "tools"}>
                    <MetricsTools
                      data={q.data}
                      range={range}
                      active={tab === "tools" && !q.isPlaceholderData}
                    />
                  </ChartVisibility>
                </TabsContent>
                <TabsContent value="cache" keepMounted>
                  <ChartVisibility visible={tab === "cache"}>
                    <MetricsCache
                      range={range}
                      active={tab === "cache" && !q.isPlaceholderData}
                    />
                  </ChartVisibility>
                </TabsContent>
                <TabsContent value="breakdown" keepMounted>
                  <ChartVisibility visible={tab === "breakdown"}>
                    <BreakdownPanel
                      from={q.data.since}
                      range={range}
                      active={tab === "breakdown" && !q.isPlaceholderData}
                    />
                  </ChartVisibility>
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
    </div>
  );
}
