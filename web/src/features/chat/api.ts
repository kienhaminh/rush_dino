import { request, segment } from "../../lib/http";
export type ReasoningEffort =
  "minimal" | "low" | "medium" | "high" | "xhigh" | "max";
export type Run = {
  id: string;
  kind?: string;
  createdAt?: string;
  state: string;
  title: string;
  error: string | null;
  model: string;
  abortRequested?: boolean;
  summary?: string | null;
  /** The run's trace, written span by span while it works. */
  traceId?: string | null;
  selectedSkills?: { name: string; path: string; hash: string }[];
};
export type ChatSkill = {
  name: string;
  description: string;
  enabled: boolean;
};
export type Message = {
  id: string;
  role: string;
  content: string;
  created_at: string;
  traceId?: string | null;
  /** Tools this reply called; its text then leads into them. */
  tool_calls?: { name: string }[] | null;
  rich_content?: {
    fallbackText: string;
    blocks: (
      | {
          type: "formatted_text";
          text: string;
          format: "plain_text" | "markdown";
        }
      | { type: "code_block"; code: string; language?: string | null }
      | {
          type: "link_list" | "link_buttons";
          items: { label: string; url: string }[];
        }
      | { type: "image"; url: string; alt?: string | null }
    )[];
  } | null;
};
export type InputField = {
  name: string;
  label: string;
  type:
    | "text"
    | "textarea"
    | "select"
    | "multiselect"
    | "boolean"
    | "number"
    | "radio"
    | "checkbox"
    | "date";
  required: boolean;
  description?: string;
  placeholder?: string;
  defaultValue?: string | number | boolean | string[];
  min?: number;
  max?: number;
  minLength?: number;
  maxLength?: number;
  options: { label: string; value: string }[];
  section?: string;
  visibleWhen?: { field: string; equals: string | number | boolean | string[] };
};
export type FormSpec = {
  kind?: "question" | "form";
  version?: number;
  columns?: 1 | 2;
  title: string;
  description?: string;
  submitLabel?: string;
  cancelLabel?: string;
  sections?: { id: string; title: string; description?: string }[];
  fields: InputField[];
};
export type InputRequest = {
  requestId: string;
  sessionId?: string;
  conversationId?: string;
  runId?: string;
  createdAt?: string;
  payload: {
    spec: FormSpec;
    approval?: { command: string; cwd: string; summary?: string };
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
    cacheReadTokens?: number | null;
    measuredAt?: string;
    compactedAt?: string | null;
  } | null;
};
export type DisplayMessage = {
  message: Message;
  order: { createdAtText: string; stream: number; position: string };
};
export type ConversationState = Omit<Conversation, "id" | "messages"> & {
  epochId?: string | null;
};
export type ConversationUpdates =
  | {
      kind: "snapshot";
      cursor: string;
      messages: DisplayMessage[];
      olderCursor: string | null;
      state: ConversationState;
    }
  | {
      kind: "delta";
      cursor: string;
      upserts: DisplayMessage[];
      removedMessageIds: string[];
      runUpserts: Run[];
      removedRunIds: string[];
      state?: ConversationState;
    };
export const chatKeys = {
  conversation: ["conversation", "desktop"] as const,
  runs: ["runs", "desktop"] as const,
  recentRuns: ["runs", "desktop", "recent"] as const,
  skillCatalog: ["skills", "catalog"] as const,
};
export const chatApi = {
  compact: (id: string) =>
    request<{ status: "compacted" | "unchanged" }>(
      `/api/conversations/${segment(id)}/compact`,
      { method: "POST", body: {} },
    ),
  skills: (signal?: AbortSignal) =>
    request<{ items: ChatSkill[] }>("/api/skill-catalog", { signal }),
  updates: (cursor?: string, signal?: AbortSignal) =>
    request<ConversationUpdates>(
      `/api/conversations/desktop/updates${cursor ? `?cursor=${segment(cursor)}` : ""}`,
      { signal },
    ),
  history: (before: string, signal?: AbortSignal) =>
    request<{ messages: DisplayMessage[]; olderCursor: string | null }>(
      `/api/conversations/desktop/messages?before=${segment(before)}`,
      { signal },
    ),
  runs: (signal?: AbortSignal) =>
    request<{ items: Run[] }>(
      "/api/runs?conversationId=desktop&kind=assistant&limit=1",
      { signal },
    ),
  recentRuns: (signal?: AbortSignal) =>
    request<{ items: Run[] }>(
      "/api/runs?conversationId=desktop&kind=assistant&state=completed&limit=3",
      { signal },
    ),
  summarizeRun: (id: string) =>
    request<{ summary: string }>(`/api/runs/${segment(id)}/summary`, {
      method: "POST",
    }),
  submit: (body: {
    message: string;
    skillNames: string[];
    profileId?: string;
    model?: string;
    thinkingMode?: ReasoningEffort;
    steering?: { runId: string; requestId: string };
  }) =>
    body.steering
      ? request<Run>(`/api/runs/${segment(body.steering.runId)}/steer`, {
          method: "POST",
          body: { message: body.message, requestId: body.steering.requestId },
        })
      : request<Run>("/api/runs", {
          method: "POST",
          body: { ...body, conversationId: "desktop" },
        }),
  answer: (
    id: string,
    values?: Record<string, unknown>,
    displayedCommand?: string,
  ) =>
    request(`/api/input-requests/${segment(id)}`, {
      method: "POST",
      body: values
        ? {
            status: "submitted",
            values,
            ...(displayedCommand !== undefined && { displayedCommand }),
          }
        : { status: "cancelled" },
    }),
};
