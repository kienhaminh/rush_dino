import { request, segment } from "../../lib/http";
export type ProviderProfile = {
  id: string;
  name: string;
  provider_kind: string;
  auth_method: string;
  default_model: string;
  base_url?: string | null;
};
export type ProviderInput = {
  name: string;
  provider_kind: string;
  auth_method: string;
  default_model: string;
  base_url?: string;
  api_key?: string;
};
export type Config = {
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
};
export const settingsApi = {
  config: (signal?: AbortSignal) => request<Config>("/api/config", { signal }),
  saveConfig: (body: Pick<Config, "log_level" | "limits">) =>
    request<Config>("/api/config", { method: "PATCH", body }),
  profiles: (signal?: AbortSignal) =>
    request<ProviderProfile[]>("/api/profiles", { signal }),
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
