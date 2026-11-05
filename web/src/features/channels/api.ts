import { request, segment } from "@/lib/http";
import type { Conversation } from "../chat/api";

export type ChannelConversation = { id: string; title: string; source: string };
export type TelegramDeliveryTransport = "bot_api" | "mtproto";
export type TelegramDeliverySettings = {
  transport: TelegramDeliveryTransport;
  apiId: number | null;
  hasApiHash: boolean;
};
export type TelegramStatus = {
  enabled: boolean;
  state: string;
  bot_username: string | null;
  last_error: string | null;
};
export type TelegramPairing = {
  state: string;
  expires_at: string | null;
  paired_users: {
    user_id: number;
    display_name: string | null;
    username: string | null;
  }[];
};
export type TelegramTotals = {
  receivedMessages: number;
  replies: number;
  activeConversations: number;
  activeParticipants: number;
  directReplies: number;
  proactiveReplies: number;
  silentTurns: number;
  cooldownSkips: number;
  mentionsOnlySkips: number;
  failedRuns: number;
  pendingReplies: number;
  retryingReplies: number;
  cancelledReplies: number;
  unconfirmedReplies: number;
  runningRuns: number;
  awaitingApproval: number;
  awaitingInput: number;
  promptTokens: number;
  completionTokens: number;
  cacheReadTokens: number;
  llmCalls: number;
  estimatedCostUsd: number | null;
  unpricedCalls: number;
  subscriptionCalls: number;
  avgResponseMs: number | null;
  p95ResponseMs: number | null;
  avgQueueMs: number | null;
  avgProcessingMs: number | null;
  avgDeliveryMs: number | null;
};
export type TelegramMetrics = {
  range: string;
  bucketUnit: "hour" | "day";
  since: string;
  generatedAt: string;
  connection: {
    state: string;
    botUsername: string | null;
    lastReceivedAt: string | null;
    lastSentAt: string | null;
    disconnects: number;
    lastError: string | null;
    firstConnectedAt?: string | null;
    lastConnectedAt?: string | null;
    history?: {
      state: string;
      botUsername: string | null;
      message: string | null;
      createdAt: string;
    }[];
  };
  totals: TelegramTotals;
  timeline: {
    bucket: string;
    receivedMessages: number;
    replies: number;
    totalTokens: number;
    estimatedCostUsd: number | null;
    unpricedCalls: number;
    subscriptionCalls: number;
  }[];
  conversations: {
    id: string;
    title: string;
    kind: string;
    lastReceivedAt: string | null;
    lastSentAt: string | null;
    lastError: string | null;
    totals: TelegramTotals;
  }[];
  models: {
    provider: string;
    model: string;
    calls: number;
    promptTokens: number;
    completionTokens: number;
    cacheReadTokens: number;
    estimatedCostUsd: number | null;
    unpricedCalls: number;
    subscriptionCalls: number;
  }[];
};
export const channelKeys = {
  all: ["channels", "conversations"] as const,
  status: ["channels", "telegram", "status"] as const,
  pairing: ["channels", "telegram", "pairing"] as const,
  savedToken: ["channels", "telegram", "saved-token"] as const,
  deliverySettings: ["channels", "telegram", "delivery-settings"] as const,
  conversation: (id: string) => ["channels", "conversation", id] as const,
};
export const channelsApi = {
  metrics: (range: string, signal?: AbortSignal, conversationId?: string) =>
    request<TelegramMetrics>(
      `/api/channels/telegram/metrics?range=${segment(range)}&tzOffsetMinutes=${-new Date().getTimezoneOffset()}${conversationId ? `&conversationId=${segment(conversationId)}` : ""}`,
      { signal },
    ),
  conversations: (signal?: AbortSignal) =>
    request<{ items: ChannelConversation[] }>("/api/conversations", { signal }),
  conversation: (id: string, signal?: AbortSignal) =>
    request<Conversation>(`/api/conversations/${segment(id)}`, { signal }),
  status: (signal?: AbortSignal) =>
    request<TelegramStatus>("/api/telegram/status", { signal }),
  pairing: (signal?: AbortSignal) =>
    request<TelegramPairing>("/api/telegram/pairing", { signal }),
  hasSavedToken: async (signal?: AbortSignal) => {
    const credentials = await request<{ telegram_bot_token?: string | null }>(
      "/api/credentials",
      { signal },
    );
    return Boolean(credentials.telegram_bot_token);
  },
  deliverySettings: async (
    signal?: AbortSignal,
  ): Promise<TelegramDeliverySettings> => {
    const [config, credentials] = await Promise.all([
      request<{ telegram: { delivery_transport?: TelegramDeliveryTransport } }>(
        "/api/config",
        { signal },
      ),
      request<{
        telegram_api_id?: number | null;
        telegram_api_hash?: string | null;
      }>("/api/credentials", { signal }),
    ]);
    return {
      transport: config.telegram.delivery_transport ?? "bot_api",
      apiId: credentials.telegram_api_id ?? null,
      hasApiHash: Boolean(credentials.telegram_api_hash),
    };
  },
  saveDeliverySettings: async (value: {
    transport: TelegramDeliveryTransport;
    apiId: number | null;
    apiHash?: string;
  }) => {
    if (value.transport === "mtproto" && value.apiId !== null) {
      await request("/api/credentials", {
        method: "PATCH",
        body: {
          telegram_api_id: value.apiId,
          ...(value.apiHash ? { telegram_api_hash: value.apiHash } : {}),
        },
      });
    }
    return request("/api/config", {
      method: "PATCH",
      body: { telegram: { delivery_transport: value.transport } },
    });
  },
  testMtproto: () =>
    request<{ connected: boolean; error: string | null }>(
      "/api/telegram/mtproto/test",
      { method: "POST" },
    ),
  connect: async (token: string) => {
    if (token.trim())
      await request("/api/credentials", {
        method: "PATCH",
        body: { telegram_bot_token: token.trim() },
      });
    return request<{
      deep_link: string;
      expires_at: string;
      bot_username: string;
    }>("/api/telegram/pairing", { method: "POST" });
  },
  cancelPairing: () => request("/api/telegram/pairing", { method: "DELETE" }),
};
