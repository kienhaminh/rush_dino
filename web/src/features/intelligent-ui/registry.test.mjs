import { describe, expect, test } from "bun:test";
import { createPanelPrompt } from "./registry.ts";

describe("panel prompt", () => {
  const prompt = createPanelPrompt();

  test("lists templates before free composition components", () => {
    for (const template of [
      "TaskOverview(dataRef)",
      "ProjectOverview(dataRef)",
      "WorkflowStatus(dataRef)",
      "ReviewList(dataRef)",
    ])
      expect(prompt.indexOf(template)).toBeGreaterThan(-1);
    expect(prompt.indexOf("ReviewList(dataRef)")).toBeLessThan(
      prompt.indexOf("`Metrics(dataRef)`"),
    );
    expect(prompt).toContain(
      'root = Panel([Text("..."), TaskOverview("binding")])',
    );
    expect(prompt).toContain(
      'root = Panel([Text("..."), Metrics("binding"), DataTable("binding"), BarChart("binding"), Checklist()])',
    );
  });
});
