import { expect, test } from "bun:test";
import type { ResearchExperiment } from "./api";
import {
  comparison,
  experimentTree,
  formatDelta,
  formatMetric,
  metricNames,
} from "./researchMeta";

function experiment(
  id: string,
  parentId: string | null,
  metrics: Record<string, number> = {},
): ResearchExperiment {
  return {
    id,
    projectId: "p",
    parentId,
    title: id,
    hypothesis: "",
    command: "",
    baseBranch: "main",
    branchName: `orx/${id}`,
    conversationId: `c-${id}`,
    missionId: `m-${id}`,
    status: "planned",
    summary: "",
    metrics,
    runCount: 0,
    createdAt: "2026-11-28T10:00:00Z",
    updatedAt: "2026-11-28T10:00:00Z",
  };
}

test("experimentTree puts each child under its parent, depth first", () => {
  const rows = experimentTree([
    experiment("base", null),
    experiment("other-root", null),
    experiment("ask", "base"),
    experiment("ask-uncertain", "ask"),
    experiment("orphan", "deleted"),
  ]);
  expect(rows.map((row) => [row.experiment.id, row.depth])).toEqual([
    ["base", 0],
    ["ask", 1],
    ["ask-uncertain", 2],
    ["other-root", 0],
    ["orphan", 0],
  ]);
});

test("comparison keeps experiments with the primary metric, highest first", () => {
  const rows = comparison(
    [
      experiment("base", null, { success: 58 }),
      experiment("ask", "base", { success: 75.1 }),
      experiment("none", null, { questions: 2 }),
    ],
    "success",
  );
  expect(rows.map((row) => row.experiment.id)).toEqual(["ask", "base"]);
});

test("metrics read as tiles with deltas against the parent", () => {
  expect(
    metricNames({ undo: 0.2, success: 75.1, questions: 1.8 }, "success"),
  ).toEqual(["success", "questions", "undo"]);
  expect(formatMetric(75.123, true)).toBe("75.1%");
  expect(formatMetric(undefined, false)).toBe("—");
  expect(formatDelta(75.1, 58)).toBe("+17.1");
  expect(formatDelta(0.2, 1.1)).toBe("−0.9");
  expect(formatDelta(1, undefined)).toBeNull();
});
