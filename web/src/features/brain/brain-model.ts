import type {
  BrainChange,
  DerivedRecord,
  MemoryFile,
  PinnedInstruction,
  SkillRecord,
  UndoReason,
} from "./api";
import type { StatusDotStatus } from "@/components/ui/status-dot";

const brainTabs = ["memory", "pins", "dreams", "skills"] as const;
export type BrainTab = (typeof brainTabs)[number];

export function brainTab(value: string | undefined): BrainTab | null {
  return brainTabs.find((tab) => tab === value) ?? null;
}

function formatBytes(bytes: number): string {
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

/** "12 Nov", or "12 Nov 2025" outside the current year. */
export function formatDay(iso: string, now = new Date(), timeZone?: string) {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const year = (date: Date) =>
    new Intl.DateTimeFormat("en-GB", { year: "numeric", timeZone }).format(
      date,
    );
  return new Intl.DateTimeFormat("en-GB", {
    day: "numeric",
    month: "short",
    year: year(at) === year(now) ? undefined : "numeric",
    timeZone,
  }).format(at);
}

/** A feed timestamp: "16:42" today, else the day. */
export function formatWhen(iso: string, now = new Date(), timeZone?: string) {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const day = (date: Date) =>
    new Intl.DateTimeFormat("en-GB", { dateStyle: "short", timeZone }).format(
      date,
    );
  if (day(at) !== day(now)) return formatDay(iso, now, timeZone);
  return new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
    timeZone,
  }).format(at);
}

/** "12 lines · 377 B · Updated 1 Oct 2026, 18:04". */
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

export const shortName = (file: MemoryFile) =>
  file.name.split("/").pop() ?? file.name;

/** Whether every word of `query` is in one of `texts`, ignoring case. */
export function matchesQuery(
  query: string,
  ...texts: (string | null | undefined)[]
) {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const haystack = texts.filter(Boolean).join("\n").toLowerCase();
  return words.every((word) => haystack.includes(word));
}

// ---- Memory records

export type RecordKind = "memory" | "guidance";
export type KindFilter = "all" | RecordKind | "notes";
export type StatusFilter = "live" | "retired";
export type RecordOrder = "recent" | "used";

/**
 * What a record's status means on Brain: `live` is in use (or Guidance held
 * for its comprehension test), `retired` was taken out of prompts or merged
 * away; anything else (dropped, rejected, still proposed) is not shown.
 */
export function recordState(status: string): StatusFilter | null {
  if (status === "active" || status === "waiting") return "live";
  if (status === "retired" || status === "superseded") return "retired";
  return null;
}

export function filterRecords(
  records: DerivedRecord[],
  {
    kind,
    status,
    query,
    actor = "all",
    changes = [],
  }: {
    kind: KindFilter;
    status: StatusFilter;
    query: string;
    actor?: ActorFilter;
    changes?: BrainChange[];
  },
) {
  if (kind === "notes") return [];
  return records
    .filter((record) => recordState(record.status) === status)
    .filter((record) => kind === "all" || record.kind === kind)
    .filter(
      (record) =>
        actor === "all" || recordLearnedBy(record.id, changes) === actor,
    )
    .filter((record) =>
      matchesQuery(
        query,
        record.text,
        record.subject,
        record.attribute,
        record.conditions,
        record.issue,
        ...record.qualifiers,
      ),
    );
}

export function sortRecords(records: DerivedRecord[], order: RecordOrder) {
  return [...records].sort((left, right) => {
    if (order === "used") {
      const leftUses = left.effect?.opportunities ?? -Infinity;
      const rightUses = right.effect?.opportunities ?? -Infinity;
      if (leftUses !== rightUses) return rightUses - leftUses;
    }
    return right.updatedAt.localeCompare(left.updatedAt);
  });
}

export function showsNotes(
  kind: KindFilter,
  status: StatusFilter,
  actor: ActorFilter,
) {
  return (
    status === "live" && actor === "all" && (kind === "all" || kind === "notes")
  );
}

export function countKinds(records: DerivedRecord[], status: StatusFilter) {
  const shown = records.filter(
    (record) => recordState(record.status) === status,
  );
  return {
    all: shown.length,
    memory: shown.filter((record) => record.kind === "memory").length,
    guidance: shown.filter((record) => record.kind === "guidance").length,
  };
}

export const kindLabel = (kind: string) =>
  kind === "guidance" ? "Guidance" : kind === "memory" ? "Memory" : kind;

export const tierLabel = (tier: string) =>
  tier === "long_term"
    ? "Long-term"
    : tier === "short_term"
      ? "Short-term"
      : tier;

export const statusLabel = (status: string) =>
  ({
    active: "In use",
    waiting: "Waiting for its test",
    retired: "Retired",
    superseded: "Merged away",
    rejected: "Rejected",
    dropped: "Dropped",
    proposed: "Proposed",
  })[status] ?? status;

/** A dream run's status, as worded in the Dreams tab. */
export const runStatusLabel = (status: string) =>
  ({
    running: "Running",
    completed: "Completed",
    skipped: "Skipped",
    stopped: "Stopped",
    deferred: "Deferred",
    failed: "Failed",
    interrupted: "Interrupted",
  })[status] ?? status;

/** A dream run's status dot (design.md §5.2 Status); runs that did no work are idle. */
export const runDot = (status: string): StatusDotStatus =>
  status === "running"
    ? "running"
    : status === "completed"
      ? "done"
      : status === "failed" || status === "interrupted"
        ? "failed"
        : "idle";

/** The 0–5 strength of a usage count, for the five-bar meter. */
export function usageLevel(uses: number) {
  if (uses <= 0) return 0;
  if (uses >= 60) return 5;
  if (uses >= 30) return 4;
  if (uses >= 15) return 3;
  if (uses >= 6) return 2;
  return 1;
}

export const triggerLabel = (trigger: string) =>
  trigger === "schedule"
    ? "Scheduled dream"
    : trigger === "manual"
      ? "Manual dream"
      : trigger;

export const verdictLabel = (verdict: string) =>
  ({
    insufficient_data: "Too little data",
    harmful: "Harmful",
    low_compliance: "Rarely followed",
    measured: "Measured",
  })[verdict] ?? verdict;

// ---- Changelog

export type ActorFilter = "all" | BrainChange["actor"];

export const actorLabel = (actor: string) =>
  ({ dreamer: "Dreamer", main: "Main", operator: "Operator" })[actor] ??
  actor.charAt(0).toUpperCase() + actor.slice(1);

export const actionLabel = (action: string) =>
  ({
    added: "Added",
    edited: "Edited",
    retired: "Retired",
    deleted: "Deleted",
  })[action] ?? action;

export const changeKindLabel = (kind: string) =>
  kind === "pin" ? "Pin" : kindLabel(kind);

export function filterChanges(
  changes: BrainChange[],
  {
    kinds,
    actor = "all",
    query = "",
  }: { kinds?: readonly string[]; actor?: ActorFilter; query?: string },
) {
  return changes
    .filter((change) => !kinds || kinds.includes(change.kind))
    .filter((change) => actor === "all" || change.actor === actor)
    .filter((change) =>
      matchesQuery(
        query,
        change.text,
        change.previousText,
        change.originalText,
        change.reason,
        change.attribute,
      ),
    );
}

/** The actors present in `changes`, in a fixed order. */
export function changeActors(changes: BrainChange[]) {
  const order = ["dreamer", "main", "operator"];
  const present = [...new Set(changes.map((change) => change.actor))];
  return present.sort(
    (left, right) =>
      (order.indexOf(left) + 1 || 99) - (order.indexOf(right) + 1 || 99),
  );
}

/** A record's changelog entries, oldest first. */
export function recordHistory(recordId: string, changes: BrainChange[]) {
  return changes
    .filter((change) => change.recordId === recordId)
    .sort((left, right) => left.at.localeCompare(right.at));
}

export function recordLearnedBy(
  recordId: string,
  changes: BrainChange[],
): string {
  const history = recordHistory(recordId, changes);
  return (
    history.find((change) => change.action === "added")?.actor ??
    history[0]?.actor ??
    "dreamer"
  );
}

export const undoReasons: { value: UndoReason; label: string }[] = [
  { value: "wrong", label: "Undo: it is wrong" },
  { value: "unclear", label: "Undo: it is unclear" },
  { value: "not_now", label: "Undo: not now" },
];

// ---- Pins

export function splitPins(pins: PinnedInstruction[], query: string) {
  const shown = pins
    .filter((pin) => matchesQuery(query, pin.text, pin.subject, pin.attribute))
    .sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
  return {
    active: shown.filter((pin) => !pin.supersededBy),
    superseded: shown.filter((pin) => pin.supersededBy),
  };
}

/** Characters of the pins that reach the prompt. */
export const deliveredChars = (pins: PinnedInstruction[]) =>
  pins
    .filter((pin) => pin.delivered)
    .reduce((sum, pin) => sum + pin.text.length, 0);

// ---- Skills

export function groupSkills(items: SkillRecord[], query = "") {
  const sorted = items
    .filter((skill) => matchesQuery(query, skill.name, skill.description))
    .sort((left, right) => left.name.localeCompare(right.name));
  return {
    yours: sorted.filter((skill) => !skill.isBuiltIn),
    builtIn: sorted.filter((skill) => skill.isBuiltIn),
  };
}
