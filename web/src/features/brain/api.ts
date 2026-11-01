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

/** The server sends knowledge graph facts in snake_case. */
export type GraphFact = {
  id: string;
  subject: string;
  predicate: string;
  object: string;
  confidence: number;
  support_count: number;
  last_seen_at: string;
  evidence: string[];
};

export type SkillEvals = {
  suiteId: string;
  inputs: number;
  lastRun: {
    runId: string;
    experimentId: string;
    status: string;
    at: string;
  } | null;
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
  evals: SkillEvals | null;
};

export type SkillInput = {
  name: string;
  description: string;
  instructions: string;
  tools: string[];
};

/** The server's most facts per request. */
export const factLimit = 100;

export const brainKeys = {
  soulMemory: ["system", "soul-memory"] as const,
  facts: ["graph", "facts"] as const,
  skills: ["skills"] as const,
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

export const graphApi = {
  facts: (signal?: AbortSignal) =>
    request<{ items: GraphFact[] }>(`/api/graph/facts?limit=${factLimit}`, {
      signal,
    }),
  deleteFact: (id: string) =>
    request<{ deleted: boolean }>(`/api/graph/facts/${segment(id)}`, {
      method: "DELETE",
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
