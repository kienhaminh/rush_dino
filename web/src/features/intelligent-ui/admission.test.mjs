import { describe, expect, test } from "bun:test";
import { admitPanel } from "./admission.ts";

function document(source) {
  return {
    version: 1,
    libraryId: "rushdino",
    libraryVersion: "1",
    panelId: "panel-1",
    source,
    sourceHash: "0".repeat(64),
    snapshotAt: "2026-10-16T00:00:00Z",
    fallbackText: "Two tasks in this snapshot.",
    scopeProjectId: null,
    dataBindings: {
      tasks: {
        title: "Tasks",
        entityType: "task",
        rows: [],
        counts: [{ label: "Total", value: 2 }],
      },
    },
    actions: [],
  };
}

describe("OpenUI source admission", () => {
  test("admits the bounded component grammar and canonicalizes string literals", () => {
    const result = admitPanel(
      document(
        "root = Panel([Text('Task overview'), Metrics(\"tasks\"), Checklist()])",
      ),
    );

    expect(result.source).toBe(
      'root = Panel([Text("Task overview"), Metrics("tasks"), Checklist()])',
    );
  });

  test("rejects tokens the expression parser would leave after the root AST", () => {
    expect(() =>
      admitPanel(document("root = Panel([Checklist()]) Unknown()")),
    ).toThrow("trailing tokens");
  });

  test("rejects characters the statement splitter would silently skip", () => {
    expect(() => admitPanel(document("root = Panel([Checklist()]);"))).toThrow(
      "unsupported characters",
    );
  });

  test.each([
    "root = Panel([Metrics($tasks)])",
    'root = Panel([Metrics(Query("tasks"))])',
    'root = Panel([OpenEntity("tasks:task-1")])',
    'root = Panel([Text("safe")])\n$reviewed = true',
    "root = Unknown([Checklist()])",
    'root = Panel([Text("safe"), DataTable("missing")])',
  ])(
    "rejects expressions outside the read-only panel contract: %s",
    (source) => {
      expect(() => admitPanel(document(source))).toThrow();
    },
  );
});
