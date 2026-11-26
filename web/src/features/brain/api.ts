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
  approvals: number;
  notifiedAt?: string | null;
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
  gate?: string | null;
  gateReason?: string | null;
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
  create: (text: string, attribute?: string) =>
    request<PinnedInstruction>("/api/pinned-instructions", {
      method: "POST",
      body: attribute?.trim() ? { text, attribute: attribute.trim() } : { text },
    }),
  update: (id: string, body: { text?: string; attribute?: string }) =>
    request<PinnedInstruction>(`/api/pinned-instructions/${segment(id)}`, {
      method: "PATCH",
      body,
    }),
  remove: (id: string) =>
    request<void>(`/api/pinned-instructions/${segment(id)}`, {
      method: "DELETE",
    }),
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
  approve: (id: string, expectedVersion?: number | null) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/approve`, {
      method: "POST",
      body: expectedVersion === undefined ? {} : { expectedVersion },
    }),
  reject: (id: string, reason: string) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/reject`, {
      method: "POST",
      body: { reason },
    }),
  undo: (id: string, reason: string) =>
    request<DreamChange>(`/api/dreams/journal/${segment(id)}/undo`, {
      method: "POST",
      body: { reason },
    }),
};
