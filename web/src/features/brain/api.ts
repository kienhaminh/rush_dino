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

export const brainKeys = {
  soulMemory: ["system", "soul-memory"] as const,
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
