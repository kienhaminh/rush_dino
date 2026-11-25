import { request, segment } from "../../lib/http";

export type SpaceScreen = {
  id: string;
  label: string;
  route: string;
  icon: string;
};

export type SpaceView = {
  id: string;
  version?: string;
  description: string;
  installed: boolean;
  enabled: boolean;
  screens: SpaceScreen[];
  error: string | null;
};

export const spaceKeys = {
  all: ["spaces"] as const,
};

export const spacesApi = {
  list: (signal?: AbortSignal) =>
    request<SpaceView[]>("/api/spaces", { signal }),
  install: (source: string) =>
    request<SpaceView>("/api/spaces/install", {
      method: "POST",
      body: { source },
    }),
  toggle: (id: string, enabled?: boolean) =>
    request<SpaceView>(`/api/spaces/${segment(id)}/toggle`, {
      method: "POST",
      body: enabled === undefined ? {} : { enabled },
    }),
  uninstall: (id: string) =>
    request<{ id: string; backup: string | null }>(
      `/api/spaces/${segment(id)}/uninstall`,
      {
        method: "POST",
        body: {},
      },
    ),
};
