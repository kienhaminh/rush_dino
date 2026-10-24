import { describe, expect, test } from "bun:test";
import { createPanelPrompt } from "./registry.ts";

describe("panel prompt", () => {
  const prompt = createPanelPrompt();

  test("leads with a titled template example", () => {
    expect(prompt).toContain(
      'root = Panel([Text("..."), TaskOverview("binding")])',
    );
  });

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
  });

  test("keeps free composition as the fallback", () => {
    expect(prompt).toContain(
      'root = Panel([Text("..."), Metrics("binding"), DataTable("binding"), BarChart("binding"), Checklist()])',
    );
  });
});
