import { describe, expect, test } from "bun:test";
import { isPanelDocument, isPanelState } from "./types.ts";

function panelDocument() {
  const rowId = "row-" + "i".repeat(600);
  const label = "Task " + "L".repeat(1_000);
  const bindingName = "tasks";
  return {
    version: 1,
    libraryId: "rushdino",
    libraryVersion: "1",
    panelId: "panel-1",
    source: 'root = Panel([DataTable("tasks")])',
    sourceHash: "0".repeat(64),
    snapshotAt: "2026-10-16T00:00:00Z",
    fallbackText: "Summary " + "F".repeat(20_000),
    scopeProjectId: null,
    dataBindings: {
      [bindingName]: {
        title: "T".repeat(400),
        entityType: "task",
        rows: [{ id: rowId, label, status: "S".repeat(200) }],
        counts: Array.from({ length: 40 }, (_, index) => ({
          label: `Count ${index} ` + "C".repeat(200),
          value: index,
        })),
      },
    },
    actions: [
      {
        id: `${bindingName}:${rowId}`,
        label,
        entityType: "task",
        entityId: rowId,
      },
    ],
  };
}

describe("panel document contract validation", () => {
  test("accepts field sizes allowed by the shared 256 KiB document limit", () => {
    const panel = panelDocument();
    expect(isPanelDocument(panel)).toBe(true);
    expect(
      isPanelState(
        { filter: "S".repeat(200), sort: "name", reviewed: false },
        panel,
      ),
    ).toBe(true);
  });

  test("rejects empty required text and actions that do not match their rows", () => {
    const emptyFallback = panelDocument();
    emptyFallback.fallbackText = "  ";
    expect(isPanelDocument(emptyFallback)).toBe(false);

    const mismatchedAction = panelDocument();
    mismatchedAction.actions[0].label = "Different row";
    expect(isPanelDocument(mismatchedAction)).toBe(false);
  });
});
