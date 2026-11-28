import { request, segment } from "../../lib/http";
export type Subscription = {
  profileId: string;
  profileName: string;
  provider: string;
  planType: string | null;
  status: string;
  observedAt: string | null;
  error: string | null;
  windows: {
    id: string;
    label: string;
    usedPercent: number;
    windowDurationMins: number | null;
    resetsAt: string | null;
  }[];
};
export type ProviderProfile = {
  id: string;
  name: string;
  provider_kind: string;
  auth_method: string;
  base_url?: string | null;
};
export type AvailableModel = {
  id: string;
  is_reasoning?: boolean | null;
  reasoning_efforts?: (
    "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
  )[];
  name?: string | null;
  /** Set when the catalog knows the model costs nothing per token. */
  is_free?: boolean;
  /** Release date in Unix seconds, when the catalog says. */
  released_at?: number | null;
  openrouter?: {
    is_free: boolean;
    is_stealth: boolean;
    free_detected_at: number | null;
  } | null;
};
export type OpenRouterSession = { session_id: string; auth_url: string };
export type ProfileSignInSession = OpenRouterSession & {
  /** RushDino receives the provider's redirect itself; nothing needs pasting. */
  callback_listening: boolean;
};
export type ProfileSignInStatus = {
  status: "waiting" | "connected" | "failed" | "expired";
  message?: string;
};
export type OpenRouterConnection = {
  status: "waiting" | "connected" | "failed";
  profile_id?: string;
  message?: string;
};
export type ProviderInput = {
  name: string;
  provider_kind: string;
  auth_method: string;
  base_url?: string;
  api_key?: string;
};
export type PermissionPolicy = "standard" | "auto_review" | "full_access";
export type AutoCompactionConfig = {
  enabled: boolean;
  idle_minutes: number;
  context_threshold_percent: number;
};
export type AgentCompactionConfig = { threshold: number; keep_recent: number };
export type Config = {
  auto_compaction?: AutoCompactionConfig;
  compaction?: AgentCompactionConfig;
  security: { permission_policy: PermissionPolicy; sandbox?: boolean };
  chat_model_choice?: { profile_id: string; model: string } | null;
  agent?: {
    typesafe_key_set?: boolean;
  };
  log_level: string;
  limits: {
    consecutive_failures_before_pause: number;
    daily_budget_usd?: number | null;
    weekly_budget_usd?: number | null;
    allow_over_budget?: boolean;
  };
  host: string;
  port: number;
  data_dir: string;
};
export type ProviderVerification = {
  ok: boolean;
  message: string;
  remoteVerified: boolean;
  verification: string;
  model?: string;
};
/** The server's record of a profile's last connection test. */
export type ProviderConnectionCheck = {
  connected: boolean;
  message: string;
  model?: string;
  checkedAt: number;
};
export type LocalCliCapability = {
  id: string;
  binary: string;
  available: boolean;
  path: string | null;
  capabilities: string[];
  usageHint: string;
  layer: string;
  authMode: string;
  boundary: string;
};
export type SystemCapabilities = {
  generatedAt: string;
  activeProvider: string | null;
  effectiveProfileId: string | null;
  localClis: LocalCliCapability[];
};
export const settingsKeys = {
  typeSafeConnection: ["typesafe-connection"] as const,
  usage: ["provider-usage"] as const,
  config: ["config"] as const,
  profiles: ["profiles"] as const,
  capabilities: ["system", "capabilities"] as const,
  models: (profileId: string) => ["provider-models", profileId] as const,
  connection: (profileId: string) =>
    ["provider-connection", profileId] as const,
};
export const settingsApi = {
  typeSafeConnection: (signal?: AbortSignal) =>
    request<ProviderConnectionCheck | null>("/api/typesafe/connection", {
      signal,
    }),
  testTypeSafeConnection: () =>
    request<ProviderConnectionCheck>("/api/typesafe/test-connection", {
      method: "POST",
    }),
  usage: (signal?: AbortSignal) =>
    request<Subscription[]>("/api/providers/usage", { signal }),
  config: (signal?: AbortSignal) => request<Config>("/api/config", { signal }),
  saveConfig: (body: Pick<Config, "log_level" | "limits">) =>
    request<Config>("/api/config", { method: "PATCH", body }),
  saveAutoCompaction: (body: {
    auto_compaction: AutoCompactionConfig;
    compaction: AgentCompactionConfig;
  }) =>
    request<Config>("/api/config", {
      method: "PATCH",
      body,
    }),
  saveSecurity: (security: Partial<Config["security"]>) =>
    request<Config>("/api/config", { method: "PATCH", body: { security } }),
  saveTypeSafeKey: (key: string) =>
    request("/api/credentials", {
      method: "PATCH",
      body: { typesafe_api_key: key },
    }),
  profiles: (signal?: AbortSignal) =>
    request<ProviderProfile[]>("/api/profiles", { signal }),
  models: (id: string, signal?: AbortSignal) =>
    request<AvailableModel[]>(`/api/providers/${segment(id)}/models`, {
      signal,
    }),
  syncCatalog: (id: string) =>
    request<{ source: string; modelCount: number }>(
      `/api/providers/${segment(id)}/verify`,
    ),
  removeProfile: (id: string) =>
    request(`/api/profiles/${segment(id)}`, { method: "DELETE" }),
  startProfileSignIn: (id: string) =>
    request<ProfileSignInSession>(
      `/api/providers/${segment(id)}/connect-oauth/start`,
      { method: "POST" },
    ),
  profileSignInStatus: (id: string, sessionId: string, signal?: AbortSignal) =>
    request<ProfileSignInStatus>(
      `/api/providers/${segment(id)}/connect-oauth/status?session_id=${segment(sessionId)}`,
      { signal },
    ),
  completeProfileSignIn: (id: string, sessionId: string, redirect: string) =>
    request<{ status: string }>(
      `/api/providers/${segment(id)}/connect-oauth/complete`,
      {
        method: "POST",
        body: { session_id: sessionId, redirect_url: redirect },
      },
    ),
  startOpenRouter: () =>
    request<OpenRouterSession>("/api/web/openrouter/connect/start", {
      method: "POST",
    }),
  openRouterStatus: (sessionId: string, signal?: AbortSignal) =>
    request<OpenRouterConnection>(
      `/api/web/openrouter/connect/status?session_id=${segment(sessionId)}`,
      { signal },
    ),
  cancelOpenRouter: (sessionId: string) =>
    request("/api/web/openrouter/connect/cancel", {
      method: "POST",
      body: { session_id: sessionId },
    }),
  createProfile: (body: ProviderInput) =>
    request<ProviderProfile>("/api/profiles", { method: "POST", body }),
  updateProfile: (id: string, body: Omit<ProviderInput, "provider_kind">) =>
    request<ProviderProfile>(`/api/profiles/${segment(id)}`, {
      method: "PUT",
      body,
    }),
  connection: (id: string, signal?: AbortSignal) =>
    request<ProviderConnectionCheck | null>(
      `/api/providers/${segment(id)}/connection`,
      { signal },
    ),
  testConnection: (id: string) =>
    request<ProviderVerification>(
      `/api/providers/${segment(id)}/test-connection`,
      { method: "POST" },
    ),
  capabilities: (signal?: AbortSignal) =>
    request<SystemCapabilities>("/api/system/capabilities", { signal }),
};
