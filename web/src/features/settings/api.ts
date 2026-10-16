import { request, segment } from "../../lib/http";
export type ProviderProfile = {
  id: string;
  name: string;
  provider_kind: string;
  auth_method: string;
  default_model: string;
  base_url?: string | null;
};
export type AvailableModel = {
  id: string;
  name?: string | null;
  is_free?: boolean;
};
export type ProviderInput = {
  name: string;
  provider_kind: string;
  auth_method: string;
  default_model: string;
  base_url?: string;
  api_key?: string;
};
export type ModelSelection = "auto" | "manual";
export type Config = {
  chat_model_choice?: { profile_id: string; model: string | null } | null;
  agent?: {
    model_selection: ModelSelection;
    /** What runs use: auto is manual until a TypeSafe key is set. */
    effective_model_selection?: ModelSelection;
    typesafe_key_set?: boolean;
  };
  log_level: string;
  limits: {
    daily_usd_global: number | null;
    daily_usd_per_project: number | null;
    consecutive_failures_before_pause: number;
  };
  host: string;
  port: number;
  data_dir: string;
};
export type ProviderVerification = {
  ok: boolean;
  message: string;
  remoteVerified: boolean;
};
export const settingsKeys = {
  config: ["config"] as const,
  profiles: ["profiles"] as const,
  models: (profileId: string) => ["provider-models", profileId] as const,
};
export const settingsApi = {
  config: (signal?: AbortSignal) => request<Config>("/api/config", { signal }),
  saveConfig: (body: Pick<Config, "log_level" | "limits">) =>
    request<Config>("/api/config", { method: "PATCH", body }),
  saveChatModelChoice: async (
    choice: NonNullable<Config["chat_model_choice"]>,
  ) => {
    const saved = await request<Config>("/api/config", {
      method: "PATCH",
      body: { chat_model_choice: choice, agent: { model_selection: "manual" } },
    });
    if (
      saved.chat_model_choice?.profile_id !== choice.profile_id ||
      saved.chat_model_choice?.model !== choice.model
    ) {
      throw new Error(
        "The server did not save the model choice. Restart the updated runtime and try again.",
      );
    }
    return saved;
  },
  saveModelSelection: (selection: ModelSelection) =>
    request<Config>("/api/config", {
      method: "PATCH",
      body: { agent: { model_selection: selection } },
    }),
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
  createProfile: (body: ProviderInput) =>
    request<ProviderProfile>("/api/profiles", { method: "POST", body }),
  updateProfile: (id: string, body: Omit<ProviderInput, "provider_kind">) =>
    request<ProviderProfile>(`/api/profiles/${segment(id)}`, {
      method: "PUT",
      body,
    }),
  verifyProfile: (id: string) =>
    request<ProviderVerification>(`/api/providers/${segment(id)}/verify`),
};
