import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import type { MetricsResponse } from "./api";
import { MetricsOverview } from "./MetricsOverview";

const emptyMetrics: MetricsResponse = {
  range: "7d",
  bucketUnit: "day",
  since: "2026-10-25T00:00:00Z",
  totals: {
    conversations: 0,
    messages: 0,
    llmCalls: 0,
    promptTokens: 0,
    completionTokens: 0,
    cacheReadTokens: 0,
    totalTokens: 0,
    estimatedCostUsd: 0,
    serviceCostUsd: 0,
    unpricedServiceRequests: 0,
    avgTtftMs: null,
    avgLatencyMs: null,
    runs: 0,
    failedRuns: 0,
    toolCalls: 0,
    toolErrors: 0,
    workflows: 0,
    cronRuns: 0,
    logErrors: 0,
  },
  timeline: [],
  models: [],
  tools: [],
  toolQuality: {
    recordedCalls: 0,
    completedCalls: 0,
    judgedCalls: 0,
    repeatedCalls: 0,
    likelyIrrelevant: 0,
    likelyArgumentMismatch: 0,
    likelyUnhelpful: 0,
    technicalFailures: [],
    judgeStatuses: [],
    byTool: [],
    bySource: [],
    byAgent: [],
    recentCalls: [],
  },
  services: [],
  subscriptions: [],
  runStates: [],
  runKinds: [],
  workflowStates: [],
  cronStatuses: [],
  logLevels: [],
  cache: { calls: 0, promptTokens: 0, cacheReadTokens: 0, hitRate: 0 },
};

const render = (data: MetricsResponse) =>
  renderToStaticMarkup(<MetricsOverview data={data} />);

test("omits empty charts, KPI sparklines, and status groups when there are no measurements", () => {
  const markup = render({
    ...emptyMetrics,
    runStates: [{ label: "completed", count: 0 }],
    workflowStates: [{ label: "completed", count: 0 }],
  });

  expect(
    markup.match(/No token or latency measurements in this range\./g),
  ).toHaveLength(1);
  expect(markup).not.toContain('class="metrics-charts"');
  expect(markup).not.toContain('class="metrics-states"');
  expect(markup).not.toContain('data-slot="chart"');
});

test("keeps independently measured latency and status data when token data is empty", () => {
  const markup = render({
    ...emptyMetrics,
    timeline: [
      {
        bucket: "2026-10-25",
        llmCalls: 1,
        promptTokens: 0,
        completionTokens: 0,
        cacheReadTokens: 0,
        avgTtftMs: 0,
        avgLatencyMs: null,
        runs: 0,
        failedRuns: 0,
        toolCalls: 0,
        toolErrors: 0,
        costUsd: 0,
      },
    ],
    workflowStates: [{ label: "completed", count: 2 }],
  });

  expect(markup).toContain("Full response and first token latency");
  expect(markup).not.toContain("Token usage by time");
  expect(markup).toContain("Workflows by state");
  expect(markup).not.toContain("Runs by state");
  expect(markup).not.toContain("None in this range.");
});

test("keeps aggregate usage and run totals visible when time buckets are unavailable", () => {
  const markup = render({
    ...emptyMetrics,
    totals: {
      ...emptyMetrics.totals,
      llmCalls: 3,
      promptTokens: 2000,
      completionTokens: 300,
      totalTokens: 2300,
      estimatedCostUsd: 0.5,
      runs: 2,
    },
  });

  expect(markup).toContain("2.3K");
  expect(markup).toContain("$0.50");
  expect(markup).toMatch(/<h3>Runs<\/h3><div class="metrics-value">2<\/div>/);
  expect(markup).toContain("Token usage");
  expect(markup).toContain("Summary available; no time series to show.");
  expect(markup).not.toContain(
    "No token or latency measurements in this range.",
  );
});

test("shows no cache hit rate when the range has no measured cache calls", () => {
  const markup = render({
    ...emptyMetrics,
    cache: { calls: 0, promptTokens: 0, cacheReadTokens: 0, hitRate: 0 },
  });

  expect(markup).toContain("Cache hit —");
});

test("shows the reported cache hit rate when cache calls were measured", () => {
  const markup = render({
    ...emptyMetrics,
    cache: { calls: 4, promptTokens: 0, cacheReadTokens: 0, hitRate: 0 },
  });

  expect(markup).toContain("Cache hit 0%");
});

test("labels new conversations and omits an error rate without tool calls", () => {
  const markup = render(emptyMetrics);
  expect(markup).toContain("New conversations");
  expect(markup).not.toContain("— errors");
  expect(markup).not.toContain("0% errors");
});

test("shows the error rate when tool calls exist", () => {
  const markup = render({
    ...emptyMetrics,
    totals: { ...emptyMetrics.totals, toolCalls: 4, toolErrors: 1 },
  });
  expect(markup).toContain("25% errors");
});
