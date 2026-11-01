import { request } from "@/lib/http";
import type { MetricsRange } from "./api";

export type AnalysisGroupBy = "day" | "agent" | "model";
export type CatalogDimension = "model" | "agent" | "epoch" | "purpose";
export type CohortFilter = {
  model?: string;
  agentId?: string;
  epochId?: string;
  purpose?: string;
};

export type TokenTotals = {
  prompt: number;
  completion: number;
  cacheRead: number;
  cacheWrite: number;
};
export type TokensPerTurn = {
  prompt: number | null;
  completion: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
};
export type CohortFigures = {
  calls: number;
  turns: number;
  toolCalls: number;
  failures: number;
  tokens: TokenTotals;
  costMicroUsd: number;
  tokensPerTurn: TokensPerTurn;
  cacheHitRate: number | null;
  costPerTurnMicroUsd: number | null;
  latencyP50Ms: number | null;
  latencyP95Ms: number | null;
  llmIterationsPerTurn: number | null;
  toolCallsPerTurn: number | null;
  failureRate: number | null;
  failureRateByClass: Record<string, number>;
  meanPromptBreakdown: Record<string, number>;
  sampleTraceIds: string[];
};
export type CohortDelta = {
  calls: number;
  turns: number;
  toolCalls: number;
  tokensPerTurn: TokensPerTurn;
  cacheHitRate: number | null;
  costPerTurnMicroUsd: number | null;
  latencyP50Ms: number | null;
  latencyP95Ms: number | null;
  llmIterationsPerTurn: number | null;
  toolCallsPerTurn: number | null;
  failureRate: number | null;
  failureRateByClass: Record<string, number | null>;
  meanPromptBreakdown: Record<string, number | null>;
};
export type CohortGroup = { key: string | null; figures: CohortFigures };
export type CompareResponse = {
  rolledUpThrough: string | null;
  a?: { figures: CohortFigures };
  b?: { figures: CohortFigures };
  delta?: CohortDelta;
  groupBy?: string;
  groups?: CohortGroup[];
};

export type PromptPartItem = {
  part: string;
  tokens: number;
  share: number | null;
  within: string | null;
  traceIds: string[];
};
export type ToolBottleneck = {
  name: string;
  calls: number;
  resultTokens: number;
  meanResultTokens: number;
  carriedTokens: number;
  traceIds: string[];
};
export type SkillBottleneck = {
  name: string;
  indexEntryTokens: number;
  indexTokens: number;
  reads: number;
  readTokens: number;
  turnsWithRead: number;
  turnsWithoutRead: number;
  meanTurnTokensWithRead: number | null;
  meanTurnTokensWithoutRead: number | null;
  traceIds: string[];
};
export type BottlenecksResponse = {
  promptParts: PromptPartItem[];
  tools: ToolBottleneck[];
  skills: { note: string; items: SkillBottleneck[] };
  cacheBreaks: {
    conversationId: string;
    agentId: string | null;
    breaks: number;
    cacheWriteTokensAfter: number;
    traceIds: string[];
  }[];
  loops: {
    traceId: string;
    conversationId: string | null;
    agentId: string | null;
    llmCalls: number;
    toolCalls: number;
    promptTokens: number;
    completionTokens: number;
    totalTokens: number;
    startedAt: string;
  }[];
};

const cohortDimensions: CatalogDimension[] = [
  "model",
  "agent",
  "epoch",
  "purpose",
];

function fromParams(from: string) {
  return new URLSearchParams({ from });
}

export const analysisKeys = {
  groups: (from: string, range: MetricsRange, groupBy: AnalysisGroupBy) =>
    ["metrics", "analysis", "groups", from, range, groupBy] as const,
  catalog: (from: string, range: MetricsRange) =>
    ["metrics", "analysis", "catalog", from, range] as const,
  compare: (
    from: string,
    range: MetricsRange,
    a: CohortFilter,
    b: CohortFilter,
  ) => ["metrics", "analysis", "compare", from, range, a, b] as const,
  bottlenecks: (from: string, range: MetricsRange) =>
    ["metrics", "analysis", "bottlenecks", from, range] as const,
};

export const analysisApi = {
  groups: (
    from: string,
    groupBy: AnalysisGroupBy | CatalogDimension,
    signal?: AbortSignal,
  ) => {
    const params = fromParams(from);
    params.set("groupBy", groupBy);
    return request<CompareResponse>(`/api/metrics/compare?${params}`, {
      signal,
    });
  },
  catalog: async (from: string, signal?: AbortSignal) => {
    const entries = await Promise.all(
      cohortDimensions.map(async (dimension) => {
        const response = await analysisApi.groups(from, dimension, signal);
        return [
          dimension,
          (response.groups ?? [])
            .map((group) => group.key)
            .filter((key): key is string => key != null && key.length > 0),
        ] as const;
      }),
    );
    return Object.fromEntries(entries) as Record<CatalogDimension, string[]>;
  },
  compare: (
    from: string,
    a: CohortFilter,
    b: CohortFilter,
    signal?: AbortSignal,
  ) => {
    const params = fromParams(from);
    for (const [prefix, cohort] of [
      ["a.", a],
      ["b.", b],
    ] as const) {
      params.set(`${prefix}model`, cohort.model ?? "");
      params.set(`${prefix}agentId`, cohort.agentId ?? "");
      params.set(`${prefix}epochId`, cohort.epochId ?? "");
      params.set(`${prefix}purpose`, cohort.purpose ?? "");
    }
    return request<CompareResponse>(`/api/metrics/compare?${params}`, {
      signal,
    });
  },
  bottlenecks: (from: string, signal?: AbortSignal) =>
    request<BottlenecksResponse>(
      `/api/metrics/bottlenecks?${fromParams(from)}`,
      {
        signal,
      },
    ),
};
