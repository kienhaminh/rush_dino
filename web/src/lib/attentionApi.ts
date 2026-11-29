import { request } from "@/lib/http";

export type SpendBudgetStatus = {
  dailySpentUsd: number;
  dailyLimitUsd: number | null;
  weeklySpentUsd: number;
  weeklyLimitUsd: number | null;
  allowOverBudget: boolean;
  dailyRatio: number | null;
  weeklyRatio: number | null;
  exceeded: boolean;
  warning: boolean;
};

export type AttentionSummary = {
  total: number;
  approvals: number;
  paused: number;
  blockers: number;
  failedRoutines: number;
  budgetAlerts: number;
  pendingChannels: number;
};

export type AttentionItem = {
  id: string;
  kind: string;
  severity: string;
  title: string;
  detail: string;
  agentId?: string | null;
  conversationId?: string | null;
  loopId?: string | null;
  requestId?: string | null;
  timestamp: string;
};

export type AttentionResponse = {
  summary: AttentionSummary;
  budget: SpendBudgetStatus;
  items: AttentionItem[];
};

export const attentionKeys = {
  all: ["attention"] as const,
};

export const attentionApi = {
  get: (signal?: AbortSignal) =>
    request<AttentionResponse>("/api/attention", { signal }),
};
