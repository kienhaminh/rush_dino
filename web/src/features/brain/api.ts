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

/** One entry of Brain's read-only changelog (`GET /api/brain/changes`). */
export type BrainChange = {
  /** The dream change id (pass it to `dreamsApi.undo`), or the pin id for a pin Main created. */
  id: string;
  at: string;
  /** `operator` marks a pin made through the former operator pin route. */
  actor: "dreamer" | "main" | "operator";
  kind: "memory" | "guidance" | "pin";
  action: "added" | "edited" | "retired" | "deleted";
  /** The stored operation, such as `rephrase`, `delete`, `pin_delete` or `pin_add`. */
  operation: string;
  /** The text after the change; for a retire or delete, the text it took away. */
  text?: string | null;
  previousText?: string | null;
  /** A pin's own words from the user, kept across the Dreamer's rewrites. */
  originalText?: string | null;
  reason?: string | null;
  recordId?: string | null;
  /** The claim attribute of the record or pin it changed. */
  attribute?: string | null;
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
  /** How a Guidance item fared in measured Main turns; only Guidance has one. */
  effect?: GuidanceEffect | null;
};

export type GuidanceEffect = {
  opportunities: number;
  complied: number;
  harmed: number;
  flagged: number;
  /** `insufficient_data`, `harmful`, `low_compliance` or `measured`. */
  verdict: string;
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

export const soulMemoryApi = {
  state: (signal?: AbortSignal) =>
    request<SoulMemoryState>("/api/system/soul-memory", { signal }),
};

export const skillsApi = {
  list: (signal?: AbortSignal) =>
    request<{ items: SkillRecord[] }>("/api/skills", { signal }),
};

export const pinnedApi = {
  list: (signal?: AbortSignal) =>
    request<{ pins: PinnedInstruction[]; budgetChars: number }>(
      "/api/pinned-instructions",
      { signal },
    ),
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
  /** Undoes a change the Dreamer applied; a 409 means it can no longer be undone. */
  undo: (id: string, reason: UndoReason) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/undo`, {
      method: "POST",
      body: { reason },
    }),
};
