import { expect, test } from "bun:test";
import type { MemoryFile, SkillRecord } from "./api";
import {
  brainTab,
  dailyDate,
  fileMeta,
  formatBytes,
  formatUpdated,
  groupSkills,
  validSkillName,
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

test("formats byte sizes", () => {
  expect(formatBytes(0)).toBe("0 B");
  expect(formatBytes(1023)).toBe("1023 B");
  expect(formatBytes(1536)).toBe("1.5 KB");
  expect(formatBytes(3 * 1024 * 1024)).toBe("3.0 MB");
});

test("takes the date of a daily note from its path label", () => {
  expect(dailyDate("memory/daily/2026-10-01.md")).toBe("2026-10-01");
  expect(dailyDate("2026-09-30.md")).toBe("2026-09-30");
  expect(dailyDate("memory/daily/notes.md")).toBeNull();
  expect(dailyDate("MEMORY.md")).toBeNull();
});

test("splits skills into yours and built-in, by name", () => {
  const { yours, builtIn } = groupSkills([
    skill({ name: "zeta" }),
    skill({ name: "code-review", isBuiltIn: true }),
    skill({ name: "alpha" }),
  ]);
  expect(yours.map((item) => item.name)).toEqual(["alpha", "zeta"]);
  expect(builtIn.map((item) => item.name)).toEqual(["code-review"]);
});

test("accepts the skill names the server accepts", () => {
  expect(validSkillName("release-checklist")).toBe(true);
  expect(validSkillName("rust2")).toBe(true);
  expect(validSkillName("")).toBe(false);
  expect(validSkillName("Release")).toBe(false);
  expect(validSkillName("-lead")).toBe(false);
  expect(validSkillName("trail-")).toBe(false);
  expect(validSkillName("dou--ble")).toBe(false);
  expect(validSkillName("../escape")).toBe(false);
  expect(validSkillName("a".repeat(65))).toBe(false);
});

test("shows a timestamp it cannot read as it came", () => {
  expect(formatUpdated("not a date", "UTC")).toBe("not a date");
});
