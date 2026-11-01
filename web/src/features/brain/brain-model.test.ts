import { expect, test } from "bun:test";
import type { GraphFact, MemoryFile, SkillRecord } from "./api";
import {
  brainTab,
  buildGraph,
  dailyDate,
  entityDetail,
  evalStatus,
  fileMeta,
  formatBytes,
  formatUpdated,
  groupSkills,
  layoutGraph,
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

const fact = (
  subject: string,
  predicate: string,
  object: string,
  evidence: string[] = [],
): GraphFact => ({
  id: `${subject}-${predicate}-${object}`,
  subject,
  predicate,
  object,
  confidence: 0.9,
  support_count: 1,
  last_seen_at: "2026-10-01T18:04:00Z",
  evidence,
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
  evals: null,
  ...patch,
});

test("reads a tab from the route and falls back to memory", () => {
  expect(brainTab("knowledge")).toBe("knowledge");
  expect(brainTab("skills")).toBe("skills");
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

test("derives entities and connections from facts", () => {
  const graph = buildGraph([
    fact("RushDino", "uses", "SQLite"),
    fact("Ankylo", "works on", "RushDino"),
    fact("RushDino", "uses", "SQLite"),
  ]);
  expect(graph.entities.map((entity) => entity.name)).toEqual([
    "RushDino",
    "SQLite",
    "Ankylo",
  ]);
  expect(graph.entities[0].degree).toBe(3);
  expect(graph.edges).toHaveLength(3);
});

test("collects an entity's facts and connections in both directions", () => {
  const facts = [
    fact("RushDino", "uses", "SQLite", ["Chat · 28 Sep"]),
    fact("Ankylo", "works on", "RushDino"),
    fact("GraphFlow", "uses", "SQLite"),
  ];
  const detail = entityDetail("RushDino", facts);
  expect(detail.facts.map((item) => item.id)).toEqual([
    "RushDino-uses-SQLite",
    "Ankylo-works on-RushDino",
  ]);
  expect(detail.connections).toEqual([
    { factId: "RushDino-uses-SQLite", label: "uses", other: "SQLite" },
    {
      factId: "Ankylo-works on-RushDino",
      label: "works on (from)",
      other: "Ankylo",
    },
  ]);
});

test("lays a graph out the same way every time, inside the canvas", () => {
  const graph = buildGraph([
    fact("A", "r", "B"),
    fact("B", "r", "C"),
    fact("C", "r", "A"),
    fact("D", "r", "A"),
  ]);
  const first = layoutGraph(graph, 600, 400);
  const second = layoutGraph(graph, 600, 400);
  expect(first).toEqual(second);
  for (const point of first.values()) {
    expect(point.x).toBeGreaterThanOrEqual(0);
    expect(point.x).toBeLessThanOrEqual(600);
    expect(point.y).toBeGreaterThanOrEqual(0);
    expect(point.y).toBeLessThanOrEqual(400);
  }
  const a = first.get("A")!;
  const b = first.get("B")!;
  expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThan(10);
});

test("keeps many unconnected groups off the edges of the canvas", () => {
  const graph = buildGraph(
    Array.from({ length: 50 }, (_, index) =>
      fact(`s${index}`, "r", `o${index}`),
    ),
  );
  const points = [...layoutGraph(graph, 640, 480).values()];
  const onEdge = points.filter(
    (point) => point.x < 34 || point.x > 606 || point.y < 34 || point.y > 446,
  );
  expect(onEdge.length).toBeLessThan(points.length / 4);
});

test("places a single entity in the middle", () => {
  const graph = buildGraph([fact("A", "is", "A")]);
  expect(layoutGraph(graph, 600, 400).get("A")).toEqual({ x: 300, y: 200 });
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

test("reads a skill's eval status from its latest run", () => {
  const run = (status: string) => ({
    suiteId: "s",
    inputs: 6,
    lastRun: { runId: "r", experimentId: "e", status, at: "" },
  });
  expect(evalStatus(null)).toBe("none");
  expect(evalStatus({ suiteId: "s", inputs: 2, lastRun: null })).toBe(
    "not-run",
  );
  expect(evalStatus(run("passed"))).toBe("passed");
  expect(evalStatus(run("failed"))).toBe("failed");
  expect(evalStatus(run("running"))).toBe("running");
});
