import { expect, test } from "bun:test";
import type {
  BrainChange,
  DerivedRecord,
  MemoryFile,
  PinnedInstruction,
  SkillRecord,
} from "./api";
import {
  brainTab,
  changeActors,
  countKinds,
  fileMeta,
  filterChanges,
  runDot,
  runStatusLabel,
  filterRecords,
  formatDay,
  formatUpdated,
  formatWhen,
  groupSkills,
  matchesQuery,
  recordHistory,
  recordLearnedBy,
  recordState,
  sortRecords,
  splitPins,
  usageLevel,
} from "./brain-model";

const file = (patch: Partial<MemoryFile> = {}): MemoryFile => ({
  name: "MEMORY.md",
  path: "/home/MEMORY.md",
  exists: true,
  updatedAt: "2026-10-01T18:04:00Z",
  sizeBytes: 377,
  lineCount: 12,
  content: "",
  ...patch,
});

const skill = (patch: Partial<SkillRecord> = {}): SkillRecord => ({
  name: "release-checklist",
  description: "",
  instructions: "",
  path: "",
  tools: [],
  isBuiltIn: false,
  enabled: true,
  usedBy: [],
  ...patch,
});

const record = (patch: Partial<DerivedRecord> = {}): DerivedRecord => ({
  id: "r1",
  scope: "global",
  kind: "memory",
  subject: "user",
  attribute: "tooling",
  claimScope: "install",
  polarity: "positive",
  conditions: "",
  tier: "short_term",
  text: "The web app uses bun.",
  qualifiers: [],
  evidence: ["o1"],
  status: "active",
  version: 1,
  createdAt: "2026-11-01T00:00:00Z",
  updatedAt: "2026-11-01T00:00:00Z",
  ...patch,
});

const change = (patch: Partial<BrainChange> = {}): BrainChange => ({
  id: "c1",
  at: "2026-11-20T10:00:00Z",
  actor: "dreamer",
  kind: "memory",
  action: "added",
  operation: "add",
  text: "The web app uses bun.",
  undoable: true,
  ...patch,
});

const pin = (patch: Partial<PinnedInstruction> = {}): PinnedInstruction => ({
  id: "p1",
  text: "Target dev",
  subject: "git",
  attribute: "branch",
  createdAt: "2026-11-01T00:00:00Z",
  updatedAt: "2026-11-01T00:00:00Z",
  delivered: true,
  ...patch,
});

test("reads a tab from the route and returns null for unknown tabs", () => {
  expect(brainTab("skills")).toBe("skills");
  expect(brainTab("pins")).toBe("pins");
  expect(brainTab("dreams")).toBe("dreams");
  expect(brainTab("memory")).toBe("memory");
  expect(brainTab("other")).toBeNull();
  expect(brainTab(undefined)).toBeNull();
});

test("describes a memory file by lines, size and update time", () => {
  expect(fileMeta(file(), "UTC")).toBe(
    "12 lines · 377 B · Updated 1 Oct 2026, 18:04",
  );
  expect(fileMeta(file({ lineCount: 1, updatedAt: null }), "UTC")).toBe(
    "1 line · 377 B",
  );
  expect(fileMeta(file({ exists: false }), "UTC")).toBe("Not written yet");
});

test("sizes a memory file in bytes, KB or MB", () => {
  const size = (sizeBytes: number) =>
    fileMeta(file({ lineCount: 1, updatedAt: null, sizeBytes }), "UTC");
  expect(size(0)).toBe("1 line · 0 B");
  expect(size(1023)).toBe("1 line · 1023 B");
  expect(size(1536)).toBe("1 line · 1.5 KB");
  expect(size(3 * 1024 * 1024)).toBe("1 line · 3.0 MB");
});

test("shows a time today, the day otherwise, and the year only when it differs", () => {
  const now = new Date("2026-11-27T12:00:00Z");
  expect(formatWhen("2026-11-27T09:05:00Z", now, "UTC")).toBe("09:05");
  expect(formatWhen("2026-11-12T09:05:00Z", now, "UTC")).toBe("12 Nov");
  expect(formatDay("2025-11-12T09:05:00Z", now, "UTC")).toBe("12 Nov 2025");
  expect(formatUpdated("not a date", "UTC")).toBe("not a date");
});

test("matches every word of a query, ignoring case", () => {
  expect(matchesQuery("", "anything")).toBe(true);
  expect(matchesQuery("BUN web", "The web app uses bun")).toBe(true);
  expect(matchesQuery("bun npm", "The web app uses bun")).toBe(false);
  expect(matchesQuery("dev", null, undefined, "Target dev")).toBe(true);
});

test("shows live records, keeps retired ones apart and hides dropped ones", () => {
  expect(recordState("active")).toBe("live");
  expect(recordState("waiting")).toBe("live");
  expect(recordState("retired")).toBe("retired");
  expect(recordState("superseded")).toBe("retired");
  expect(recordState("dropped")).toBeNull();
  expect(recordState("rejected")).toBeNull();
  expect(recordState("proposed")).toBeNull();

  const records = [
    record({ id: "old", updatedAt: "2026-11-01T00:00:00Z" }),
    record({ id: "new", updatedAt: "2026-11-02T00:00:00Z" }),
    record({ id: "rule", kind: "guidance", text: "When asked, reply short." }),
    record({ id: "gone", status: "retired" }),
    record({ id: "drop", status: "dropped" }),
  ];
  const ids = (list: DerivedRecord[]) => list.map((item) => item.id);
  expect(
    ids(filterRecords(records, { kind: "all", status: "live", query: "" })),
  ).toEqual(["old", "new", "rule"]);
  expect(
    ids(
      filterRecords(records, { kind: "guidance", status: "live", query: "" }),
    ),
  ).toEqual(["rule"]);
  expect(
    ids(filterRecords(records, { kind: "all", status: "retired", query: "" })),
  ).toEqual(["gone"]);
  expect(
    ids(
      filterRecords(records, { kind: "all", status: "live", query: "reply" }),
    ),
  ).toEqual(["rule"]);
  expect(countKinds(records, "live")).toEqual({
    all: 3,
    memory: 2,
    guidance: 1,
  });
});

test("sorts by usage with missing effects last, or by most recently updated", () => {
  const used = (opportunities: number) => ({
    opportunities,
    complied: 0,
    harmed: 0,
    flagged: 0,
    verdict: "measured",
  });
  const records = [
    record({ id: "unmeasured", updatedAt: "2026-11-05T00:00:00Z" }),
    record({
      id: "older-tie",
      effect: used(6),
      updatedAt: "2026-11-02T00:00:00Z",
    }),
    record({ id: "most-used", effect: used(12) }),
    record({
      id: "newer-tie",
      effect: used(6),
      updatedAt: "2026-11-04T00:00:00Z",
    }),
    record({
      id: "unused",
      effect: used(0),
      updatedAt: "2026-11-03T00:00:00Z",
    }),
  ];

  expect(sortRecords(records, "used").map((item) => item.id)).toEqual([
    "most-used",
    "newer-tie",
    "older-tie",
    "unused",
    "unmeasured",
  ]);
  expect(sortRecords(records, "recent").map((item) => item.id)).toEqual([
    "unmeasured",
    "newer-tie",
    "unused",
    "older-tie",
    "most-used",
  ]);
});

test("filters the changelog by kind, actor and text", () => {
  const changes = [
    change({ id: "a" }),
    change({ id: "b", kind: "guidance", text: "When asked, reply short." }),
    change({ id: "c", kind: "pin", actor: "main", undoable: false }),
    change({ id: "d", kind: "pin", actor: "operator", undoable: false }),
    // A deleted Guidance item keeps its kind and attribute.
    change({
      id: "g",
      kind: "guidance",
      action: "deleted",
      operation: "delete",
      attribute: "tone",
    }),
  ];
  const ids = (list: BrainChange[]) => list.map((item) => item.id);
  expect(ids(filterChanges(changes, {}))).toEqual(["a", "b", "c", "d", "g"]);
  expect(ids(filterChanges(changes, { kinds: ["guidance"] }))).toEqual([
    "b",
    "g",
  ]);
  expect(ids(filterChanges(changes, { kinds: ["memory"] }))).toEqual(["a"]);
  expect(ids(filterChanges(changes, { query: "tone" }))).toEqual(["g"]);
  expect(ids(filterChanges(changes, { kinds: ["pin"] }))).toEqual(["c", "d"]);
  expect(ids(filterChanges(changes, { kinds: [] }))).toEqual([]);
  expect(ids(filterChanges(changes, { actor: "main" }))).toEqual(["c"]);
  expect(ids(filterChanges(changes, { query: "reply" }))).toEqual(["b"]);
  expect(
    ids(
      filterChanges(
        [change({ id: "e", text: null, previousText: "npm test" })],
        {
          query: "npm",
        },
      ),
    ),
  ).toEqual(["e"]);
  expect(changeActors(changes)).toEqual(["dreamer", "main", "operator"]);
});

test("lists a record's history oldest first", () => {
  const history = recordHistory("r1", [
    change({ id: "late", recordId: "r1", at: "2026-11-21T00:00:00Z" }),
    change({ id: "other", recordId: "r2" }),
    change({ id: "early", recordId: "r1", at: "2026-11-19T00:00:00Z" }),
  ]);
  expect(history.map((item) => item.id)).toEqual(["early", "late"]);
});

test("attributes a record to its earliest addition, earliest change, or Dreamer", () => {
  const olderEdit = change({
    recordId: "r1",
    at: "2026-11-18T00:00:00Z",
    action: "edited",
    actor: "operator",
  });
  const newerEdit = change({
    recordId: "r1",
    at: "2026-11-19T00:00:00Z",
    action: "edited",
    actor: "dreamer",
  });
  const firstAdd = change({ recordId: "r1", actor: "main" });
  const laterAdd = change({ recordId: "r1", at: "2026-11-21T00:00:00Z" });

  expect(
    recordLearnedBy("r1", [laterAdd, newerEdit, firstAdd, olderEdit]),
  ).toBe("main");
  expect(recordLearnedBy("r1", [newerEdit, olderEdit])).toBe("operator");
  expect(recordLearnedBy("r2", [firstAdd])).toBe("dreamer");
});

test("grades usage into five bars", () => {
  expect([0, 1, 6, 15, 30, 60].map(usageLevel)).toEqual([0, 1, 2, 3, 4, 5]);
});

test("splits pins into active and replaced, newest first", () => {
  const { active, superseded } = splitPins(
    [
      pin({ id: "a", updatedAt: "2026-11-01T00:00:00Z" }),
      pin({ id: "b", updatedAt: "2026-11-03T00:00:00Z" }),
      pin({ id: "c", supersededBy: "b", text: "Target main" }),
    ],
    "",
  );
  expect(active.map((item) => item.id)).toEqual(["b", "a"]);
  expect(superseded.map((item) => item.id)).toEqual(["c"]);
  expect(
    splitPins([pin(), pin({ id: "x", text: "Use bun" })], "bun").active,
  ).toHaveLength(1);
});

test("splits skills into yours and built-in, by name, and filters them", () => {
  const items = [
    skill({ name: "zeta" }),
    skill({ name: "code-review", isBuiltIn: true }),
    skill({ name: "alpha", description: "Release notes" }),
  ];
  const { yours, builtIn } = groupSkills(items);
  expect(yours.map((item) => item.name)).toEqual(["alpha", "zeta"]);
  expect(builtIn.map((item) => item.name)).toEqual(["code-review"]);
  expect(groupSkills(items, "release").yours.map((item) => item.name)).toEqual([
    "alpha",
  ]);
});

test("gives each dream run status its dot and words", () => {
  expect(runDot("running")).toBe("running");
  expect(runDot("completed")).toBe("done");
  expect(runDot("failed")).toBe("failed");
  expect(runDot("interrupted")).toBe("failed");
  expect(runDot("skipped")).toBe("idle");
  expect(runStatusLabel("deferred")).toBe("Deferred");
  expect(runStatusLabel("something_new")).toBe("something_new");
});
