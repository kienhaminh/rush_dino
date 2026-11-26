import { request, segment } from "../../lib/http";

export type MemoryFile = {
  name: string;
  path: string;
  exists: boolean;
  updatedAt: string | null;
  sizeBytes: number;
  lineCount: number;
  content: string;
};

export type SoulMemoryState = {
  dataDir: string;
  bootstrap: MemoryFile;
  soul: MemoryFile;
  memory: MemoryFile;
  identityFiles: MemoryFile[];
  dailyFiles: MemoryFile[];
};

export type SkillRecord = {
  name: string;
  description: string;
  instructions: string;
  path: string;
  tools: string[];
  isBuiltIn: boolean;
  enabled: boolean;
  usedBy: { id: string; name: string }[];
};

export type SkillInput = {
  name: string;
  description: string;
  instructions: string;
  tools: string[];
};

export type PinnedInstruction = {
  id: string;
  text: string;
  subject: string;
  attribute: string;
  conversationId?: string | null;
  sourceMessageId?: string | null;
  createdAt: string;
  updatedAt: string;
  supersededBy?: string | null;
  delivered: boolean;
};

export type DreamRun = {
  id: string;
  scope: string;
  trigger: string;
  status: string;
  detail?: string | null;
  observations: number;
  operations: number;
  tokens: number;
  /** @deprecated The server no longer sends it: no dream waits for approval. */
  approvals?: number;
  traceId?: string | null;
  startedAt: string;
  finishedAt?: string | null;
};

export type DreamChange = {
  id: string;
  dreamId: string;
  scope: string;
  operation: string;
  recordId?: string | null;
  inputs: string[];
  baseVersion?: number | null;
  text?: string | null;
  detail: unknown;
  evidence: string[];
  status: string;
  reason?: string | null;
  createdAt: string;
  decidedAt?: string | null;
  /** `auto` for every change the Dreamer applied; `approval` only on older changes. */
  gate?: string | null;
  gateReason?: string | null;
  undoneAt?: string | null;
  /** The Pinned instruction a `pin_*` change edits. */
  pinId?: string | null;
};

/** Why the operator undoes a change. */
export type UndoReason = "wrong" | "unclear" | "not_now";

export const UNDO_REASONS: readonly UndoReason[] = [
  "wrong",
  "unclear",
  "not_now",
];

/** One entry of Brain's read-only changelog (`GET /api/brain/changes`). */
export type BrainChange = {
  /** The dream change id (pass it to `dreamsApi.undo`), or the pin id for a pin Main created. */
  id: string;
  at: string;
  actor: "dreamer" | "main";
  kind: "memory" | "guidance" | "pin";
  action: "added" | "edited" | "retired" | "deleted";
  /** The stored operation, such as `rephrase`, `delete`, `pin_merge` or `pin_add`. */
  operation: string;
  /** The text after the change; for a retire or delete, the text it took away. */
  text?: string | null;
  previousText?: string | null;
  /** A pin's own words from the user, kept across the Dreamer's rewrites. */
  originalText?: string | null;
  reason?: string | null;
  recordId?: string | null;
  pinId?: string | null;
  dreamId?: string | null;
  undoable: boolean;
  undoneAt?: string | null;
};

export type DerivedRecord = {
  id: string;
  scope: string;
  kind: string;
  subject: string;
  attribute: string;
  claimScope: string;
  polarity: string;
  conditions: string;
  target?: string | null;
  issue?: string | null;
  tier: string;
  text: string;
  qualifiers: string[];
  evidence: string[];
  status: string;
  version: number;
  createdAt: string;
  updatedAt: string;
};

export const brainKeys = {
  soulMemory: ["system", "soul-memory"] as const,
  skills: ["skills"] as const,
  pins: ["pinned-instructions"] as const,
  dreamRuns: ["dreams", "runs"] as const,
  dreamJournal: ["dreams", "journal"] as const,
  dreamRecords: ["dreams", "records"] as const,
  changes: ["brain", "changes"] as const,
};

/** The Brain is read-only: the server has no route for this any more. */
const removed = <T>(what: string, ...args: unknown[]): Promise<T> => {
  void args;
  return Promise.reject(
    new Error(
      `${what} is no longer available: Brain is managed by the bots. Tell Main instead.`,
    ),
  );
};

export const soulMemoryApi = {
  state: (signal?: AbortSignal) =>
    request<SoulMemoryState>("/api/system/soul-memory", { signal }),
  saveCoreFile: (filename: string, content: string) =>
    request<MemoryFile>("/api/system/soul-memory/file", {
      method: "PATCH",
      body: { filename, content },
    }),
  saveDaily: (date: string, content: string) =>
    request<MemoryFile>(`/api/system/soul-memory/daily/${segment(date)}`, {
      method: "PUT",
      body: { content },
    }),
};

export const skillsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: SkillRecord[] }>("/api/skills", { signal }),
  save: (body: SkillInput) =>
    request<SkillRecord>("/api/skills", { method: "POST", body }),
  remove: (name: string) =>
    request<{ deleted: boolean }>(`/api/skills/${segment(name)}`, {
      method: "DELETE",
    }),
};

export const pinnedApi = {
  list: (signal?: AbortSignal) =>
    request<{ pins: PinnedInstruction[]; budgetChars: number }>(
      "/api/pinned-instructions",
      { signal },
    ),
  /** @deprecated Removed: pins come from what the user tells Main. */
  create: (text: string, attribute?: string) =>
    removed<PinnedInstruction>(
      "Creating a pinned instruction",
      text,
      attribute,
    ),
  /** @deprecated Removed: the Dreamer maintains pins. */
  update: (id: string, body: { text?: string; attribute?: string }) =>
    removed<PinnedInstruction>("Editing a pinned instruction", id, body),
  /** @deprecated Removed: the Dreamer maintains pins. */
  remove: (id: string) => removed<void>("Removing a pinned instruction", id),
};

export const dreamsApi = {
  runs: (signal?: AbortSignal) =>
    request<{ runs: DreamRun[] }>("/api/dreams?limit=20", { signal }),
  journal: (signal?: AbortSignal) =>
    request<{ changes: DreamChange[] }>("/api/dreams/journal?limit=100", {
      signal,
    }),
  records: (signal?: AbortSignal) =>
    request<{ records: DerivedRecord[] }>("/api/dreams/records", { signal }),
  /** Brain's changelog, newest first: what the bots added, edited, retired and deleted. */
  changes: (signal?: AbortSignal, limit = 100) =>
    request<{ changes: BrainChange[] }>(`/api/brain/changes?limit=${limit}`, {
      signal,
    }),
  /** @deprecated Removed: the Dreamer applies every change by itself. */
  approve: (id: string, expectedVersion?: number | null) =>
    removed<DreamChange>("Approving a dream change", id, expectedVersion),
  /** @deprecated Removed: undo an applied change instead. */
  reject: (id: string, reason: string) =>
    removed<DreamChange>("Rejecting a dream change", id, reason),
  /** Undoes a change the Dreamer applied; any reason outside `UNDO_REASONS` is sent as `wrong`. */
  undo: (id: string, reason: UndoReason | string = "wrong") =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/undo`, {
      method: "POST",
      body: {
        reason: (UNDO_REASONS as readonly string[]).includes(reason)
          ? reason
          : "wrong",
      },
    }),
};
