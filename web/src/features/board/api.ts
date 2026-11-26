import { request, segment } from "@/lib/http";

export type BotTaskStatus =
  | "backlog"
  | "in_progress"
  | "review"
  | "blocked"
  | "done";

export type BotTaskPriority = "low" | "medium" | "high" | "urgent";

export type BotTask = {
  id: string;
  title: string;
  description: string;
  status: BotTaskStatus;
  priority: BotTaskPriority;
  assignedAgent?: string | null;
  position: number;
  lastMessageId?: string | null;
  expectedProof?: string | null;
  labels: string[];
  createdBy: string;
  createdAt: string;
  updatedAt: string;
  completedAt?: string | null;
};

export type UpdateBotTaskInput = {
  title?: string;
  description?: string;
  status?: BotTaskStatus;
  priority?: BotTaskPriority;
  assignedAgent?: string;
  position?: number;
  expectedProof?: string;
  labels?: string[];
};

export const BOARD_COLUMNS: {
  id: BotTaskStatus;
  label: string;
  hint: string;
}[] = [
  { id: "backlog", label: "Backlog", hint: "Queued for a bot" },
  { id: "in_progress", label: "In Progress", hint: "Active bot work" },
  { id: "review", label: "Review", hint: "Awaiting verification" },
  { id: "blocked", label: "Blocked", hint: "Needs operator input" },
  { id: "done", label: "Done", hint: "Completed" },
];

export const PRIORITY_OPTIONS: { value: BotTaskPriority; label: string }[] = [
  { value: "urgent", label: "Urgent" },
  { value: "high", label: "High" },
  { value: "medium", label: "Medium" },
  { value: "low", label: "Low" },
];

export const boardKeys = {
  all: ["board-tasks"] as const,
};

export const boardApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: BotTask[] }>("/api/tasks", { signal }),
  update: (id: string, body: UpdateBotTaskInput) =>
    request<BotTask>(`/api/tasks/${segment(id)}`, {
      method: "PATCH",
      body,
    }),
  remove: (id: string) =>
    request<{ deleted: boolean; id: string }>(`/api/tasks/${segment(id)}`, {
      method: "DELETE",
    }),
  dispatch: (id: string, body: { agentId?: string } = {}) =>
    request<{ task: BotTask; messageId: string }>(
      `/api/tasks/${segment(id)}/dispatch`,
      {
        method: "POST",
        body,
      },
    ),
};
