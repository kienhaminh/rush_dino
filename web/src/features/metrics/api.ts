import type { Subscription } from "../settings/api";
import { request } from "@/lib/http";
export type MetricsRange = "24h" | "7d" | "30d";
export type LabelCount = { label: string; count: number };
export type MetricsTotals = {
  conversations: number;
  messages: number;
  llmCalls: number;
  promptTokens: number;
  completionTokens: number;
  cacheReadTokens: number;
  totalTokens: number;
  estimatedCostUsd: number;
  serviceCostUsd: number;
  unpricedServiceRequests: number;
  avgTtftMs: number | null;
  avgLatencyMs: number | null;
  runs: number;
  failedRuns: number;
  toolCalls: number;
  toolErrors: number;
  workflows: number;
  cronRuns: number;
  logErrors: number;
};
export type MetricsBucket = Pick<
  MetricsTotals,
  | "llmCalls"
  | "promptTokens"
  | "completionTokens"
  | "cacheReadTokens"
  | "avgTtftMs"
  | "avgLatencyMs"
  | "runs"
  | "failedRuns"
  | "toolCalls"
  | "toolErrors"
> & { bucket: string; costUsd: number };
export type QualityGroup = {
  label: string;
  calls: number;
  errors: number;
  blocked: number;
  judged: number;
  avgRelevance: number | null;
  avgArgumentsAlignment: number | null;
  avgUsefulness: number | null;
};
export type ToolQuality = {
  recordedCalls: number;
  completedCalls: number;
  judgedCalls: number;
  repeatedCalls: number;
  likelyIrrelevant: number;
  likelyArgumentMismatch: number;
  likelyUnhelpful: number;
  technicalFailures: LabelCount[];
  judgeStatuses: LabelCount[];
  byTool: QualityGroup[];
  bySource: QualityGroup[];
  byAgent: QualityGroup[];
  recentCalls: {
    id: string;
    traceId: string | null;
    agentId: string;
    provider: string;
    model: string;
    selectionSource: string;
    toolName: string;
    status: string;
    failureKind: string | null;
    failureCode: string | null;
    durationMs: number | null;
    repeatCount: number;
    taskExcerpt: string;
    resultExcerpt: string | null;
    judgeStatus: string;
    relevance: number | null;
    argumentsAlignment: number | null;
    usefulness: number | null;
    createdAt: string;
  }[];
};
export type ToolOutcomeCounts = {
  succeeded: number;
  failed: number;
  blocked: number;
  running: number;
};
export type ToolActivity = {
  timeline: (ToolOutcomeCounts & { bucket: string })[];
  hours: (ToolOutcomeCounts & { date: string; hour: number })[];
  firstRecordedAt: string | null;
  until: string;
  source: "tool_invocations";
  tools: string[];
};
export type ToolOptimizationTool = ToolOutcomeCounts & {
  name: string;
  calls: number;
  timedCalls: number;
  p95DurationMs: number | null;
  totalDurationMs: number | null;
  quality: {
    bucket: string;
    calls: number;
    judged: number;
    irrelevant: number;
    argumentMismatch: number;
    unhelpful: number;
  }[];
};
export type ToolOptimization = { tools: ToolOptimizationTool[] };
export type MetricsResponse = {
  range: string;
  bucketUnit: string;
  since: string;
  totals: MetricsTotals;
  timeline: MetricsBucket[];
  models: {
    provider: string;
    model: string;
    calls: number;
    promptTokens: number;
    completionTokens: number;
    totalTokens: number;
    costUsd: number;
  }[];
  tools: {
    name: string;
    calls: number;
    errors: number;
    avgDurationMs: number | null;
  }[];
  toolQuality: ToolQuality;
  toolActivity?: ToolActivity;
  toolOptimization?: ToolOptimization;
  services: {
    service: string;
    operation: string;
    requests: number;
    unpricedRequests: number;
    costUsd: number;
  }[];
  subscriptions: Subscription[];
  runStates: LabelCount[];
  runKinds: LabelCount[];
  workflowStates: LabelCount[];
  cronStatuses: LabelCount[];
  logLevels: LabelCount[];
  cache: {
    calls: number;
    promptTokens: number;
    cacheReadTokens: number;
    hitRate: number | null;
  };
};
export type PromptCacheReport = {
  range: string;
  since: string;
  conversations: { id: string; title: string; calls: number }[];
  selectedConversationId: string | null;
  points: {
    id: string;
    callIndex: number;
    createdAt: string;
    provider: string;
    model: string;
    promptTokens: number;
    cacheReadTokens: number | null;
    uncachedTokens: number | null;
  }[];
  summary: {
    calls: number;
    reportedCalls: number;
    promptTokens: number;
    reportedPromptTokens: number;
    cacheReadTokens: number;
    hitRate: number | null;
  };
  truncated: boolean;
};
export function metricsParams(range: MetricsRange) {
  return new URLSearchParams({
    range,
    tzOffsetMinutes: String(-new Date().getTimezoneOffset()),
  });
}
export const metricsApi = {
  overview: (range: MetricsRange, signal?: AbortSignal, toolName?: string) => {
    const params = metricsParams(range);
    if (toolName) params.set("toolName", toolName);
    return request<MetricsResponse>(`/api/metrics?${params}`, { signal });
  },
  cache: (
    range: MetricsRange,
    conversationId: string,
    signal?: AbortSignal,
  ) => {
    const p = metricsParams(range);
    if (conversationId) p.set("conversationId", conversationId);
    return request<PromptCacheReport>(`/api/metrics/prompt-cache?${p}`, {
      signal,
    });
  },
};
