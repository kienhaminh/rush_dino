import { describe, expect, test } from "bun:test";
import type { ProcessDefinition } from "../processes/api";
import type { TaskProposal } from "./api";
import { approvedText, phaseOneText } from "./preparation-model";

const proposal: TaskProposal = {
  title: "Release notes",
  request: "Rewrite the 0.9.2 notes.",
  criteria: ["Leads with the three changes that matter most"],
  processId: null,
  changes: "Narrowed to the 0.9.2 notes.",
};
const process = {
  id: "proc_notes",
  name: "Release notes",
  mode: "fixed",
  graph: { nodes: [{ id: "__start" }, { id: "draft_notes" }] },
} as unknown as ProcessDefinition;

describe("approvedText", () => {
  test("names the planner when no Workflow is pinned", () => {
    expect(approvedText(proposal)).toBe(
      "Approved. The planner chooses how Phase 1 runs.",
    );
  });

  test("names the pinned Workflow", () => {
    expect(
      approvedText({ ...proposal, processId: "proc_notes" }, [process]),
    ).toBe("Approved. Phase 1 runs on Release notes.");
  });

  test("falls back when nothing was approved", () => {
    expect(approvedText(null)).toBe("Approved.");
  });
});

describe("phaseOneText", () => {
  test("lists a pinned Workflow's steps without internal nodes", () => {
    expect(
      phaseOneText({ ...proposal, processId: "proc_notes" }, [process]),
    ).toEqual({ name: "Release notes", detail: "Fixed · draft notes" });
  });
});
