import { request, segment } from "../../lib/http";
export type Run = {
  id: string;
  state: string;
  title: string;
  error: string | null;
  model: string;
};
export type Message = {
  id: string;
  role: string;
  content: string;
  created_at: string;
  traceId?: string | null;
};
export type InputField = {
  name: string;
  label: string;
  type: "text" | "textarea" | "select" | "multiselect" | "boolean" | "number";
  required: boolean;
  description?: string;
  placeholder?: string;
  defaultValue?: string | number | boolean | string[];
  min?: number;
  max?: number;
  minLength?: number;
  maxLength?: number;
  options: { label: string; value: string }[];
};
export type InputRequest = {
  requestId: string;
  payload: {
    spec: {
      title: string;
      description?: string;
      submitLabel?: string;
      cancelLabel?: string;
      fields: InputField[];
    };
  };
};
export type Conversation = {
  id: string;
  messages: Message[];
  activeRun: Run | null;
  pendingInputRequests: InputRequest[];
  latestMetrics?: {
    provider: string;
    model: string;
    promptTokens: number;
    completionTokens: number;
    totalTokens: number;
    limitTokens?: number | null;
    contextTokens?: number | null;
  } | null;
};
export const chatKeys = {
  conversation: ["conversation", "desktop"] as const,
  runs: ["runs", "desktop"] as const,
};
export const chatApi = {
  conversation: (signal?: AbortSignal) =>
    request<Conversation>("/api/conversations/desktop", { signal }),
  runs: (signal?: AbortSignal) =>
    request<{ items: Run[] }>(
      "/api/runs?conversationId=desktop&kind=assistant&limit=1",
      { signal },
    ),
  submit: (body: { message: string; profileId?: string; model?: string }) =>
    request<Run>("/api/runs", {
      method: "POST",
      body: { ...body, conversationId: "desktop" },
    }),
  abort: (id: string) =>
    request<Run>(`/api/runs/${segment(id)}/abort`, { method: "POST" }),
  answer: (id: string, values?: Record<string, unknown>) =>
    request(`/api/input-requests/${segment(id)}`, {
      method: "POST",
      body: values ? { status: "submitted", values } : { status: "cancelled" },
    }),
};
