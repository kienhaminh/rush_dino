import { request, segment } from "../../lib/http";

export type ConversationSummary = {
  id: string;
  title: string;
  createdAt: string;
  updatedAt: string;
  ownerId: string;
  source: string;
  kind: "user" | "agent";
  projectId: string | null;
  parentId: string | null;
};

export type ConversationListResponse = {
  items: ConversationSummary[];
};

export type EpochListItem = {
  epochId: string;
  digest: string;
  boundAt: string;
  staticTokens: number;
  skills: number;
  agents: number;
};

export type EpochListResponse = {
  items: EpochListItem[];
};

export type EpochLayerDiff = {
  layer: string;
  changed: boolean;
  tokensA: number;
  tokensB: number;
  addedLines: string[];
  removedLines: string[];
};

export type NamedTokens = {
  name: string;
  tokens: number;
};

export type NamedChange = {
  name: string;
  tokensA: number;
  tokensB: number;
  delta: number;
};

export type NamedDiff = {
  added: NamedTokens[];
  removed: NamedTokens[];
  changed: NamedChange[];
};

export type TokenPair = {
  a: number;
  b: number;
  delta: number;
};

export type PerCall = {
  a: number | null;
  b: number | null;
  delta: number | null;
};

export type EpochTokens = {
  prompt: number;
  completion: number;
  cacheRead: number;
  cacheWrite: number;
};

export type EpochTokensPerTurn = {
  prompt: number | null;
  completion: number | null;
  cacheRead: number | null;
  cacheWrite: number | null;
};

export type EpochCohortFigures = {
  calls: number;
  turns: number;
  toolCalls: number;
  failures: number;
  tokens: EpochTokens;
  costMicroUsd: number;
  tokensPerTurn: EpochTokensPerTurn;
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

export type EpochCohortDelta = {
  calls: number;
  turns: number;
  toolCalls: number;
  tokensPerTurn: EpochTokensPerTurn;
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

export type EpochMeasured = {
  promptTokensPerCall: PerCall;
  a: EpochCohortFigures;
  b: EpochCohortFigures;
  delta: EpochCohortDelta;
};

export type EpochDiffResponse = {
  epochA: string;
  epochB: string;
  empty: boolean;
  layers: EpochLayerDiff[];
  skills: NamedDiff;
  agents: NamedDiff;
  toolDigestChanged: boolean;
  staticTokens: TokenPair;
  agentPromptTokens: TokenPair;
  measured: EpochMeasured | null;
};

export const epochKeys = {
  conversations: ["metrics", "conversations"] as const,
  history: (conversationId: string) =>
    ["metrics", "epochs", conversationId] as const,
  diff: (conversationId: string, epochA: string, epochB: string) =>
    ["metrics", "epochs", "diff", conversationId, epochA, epochB] as const,
};

export const epochsApi = {
  conversations: (signal?: AbortSignal) =>
    request<ConversationListResponse>("/api/conversations", { signal }),
  history: (conversationId: string, signal?: AbortSignal) =>
    request<EpochListResponse>(
      `/api/epochs?conversationId=${segment(conversationId)}`,
      { signal },
    ),
  diff: (epochA: string, epochB: string, signal?: AbortSignal) =>
    request<EpochDiffResponse>(
      `/api/epochs/${segment(epochA)}/diff/${segment(epochB)}`,
      { signal },
    ),
};
