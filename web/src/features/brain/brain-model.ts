import type { MemoryFile, SkillRecord } from "./api";

export const brainTabs = ["memory", "pins", "dreams", "skills"] as const;
export type BrainTab = (typeof brainTabs)[number];

export function brainTab(value: string | undefined): BrainTab | null {
  return brainTabs.find((tab) => tab === value) ?? null;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function formatUpdated(iso: string, timeZone?: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const day = new Intl.DateTimeFormat("en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
    timeZone,
  }).format(at);
  const time = new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
    timeZone,
  }).format(at);
  return `${day}, ${time}`;
}

/** "12 lines · 377 B · Updated 1 Oct 2026, 18:04", as in the mock. */
export function fileMeta(file: MemoryFile, timeZone?: string): string {
  if (!file.exists) return "Not written yet";
  const parts = [
    `${file.lineCount} ${file.lineCount === 1 ? "line" : "lines"}`,
    formatBytes(file.sizeBytes),
  ];
  if (file.updatedAt)
    parts.push(`Updated ${formatUpdated(file.updatedAt, timeZone)}`);
  return parts.join(" · ");
}

/** The `YYYY-MM-DD` of a daily note labelled `memory/daily/<date>.md`. */
export function dailyDate(name: string): string | null {
  return /(?:^|\/)(\d{4}-\d{2}-\d{2})\.md$/.exec(name)?.[1] ?? null;
}

export function groupSkills(items: SkillRecord[]) {
  const sorted = [...items].sort((left, right) =>
    left.name.localeCompare(right.name),
  );
  return {
    yours: sorted.filter((skill) => !skill.isBuiltIn),
    builtIn: sorted.filter((skill) => skill.isBuiltIn),
  };
}

/** Mirrors the server's rule: 1-64 lowercase letters, digits and single hyphens. */
export function validSkillName(name: string): boolean {
  return name.length <= 64 && /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(name);
}
