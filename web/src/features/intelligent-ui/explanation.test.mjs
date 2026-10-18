import { describe, expect, test } from "bun:test";
import { panelExplanation } from "./types.ts";

const panel = {
  fallbackText: "Projects: 2\n- Alpha (active)\n- Beta (active)",
};

describe("panelExplanation", () => {
  test("drops the server snapshot appended to the agent text", () => {
    expect(
      panelExplanation(`Here is the overview.\n\n${panel.fallbackText}`, panel),
    ).toBe("Here is the overview.");
  });

  test("returns nothing when the text is only the snapshot", () => {
    expect(panelExplanation(panel.fallbackText, panel)).toBe("");
  });

  test("keeps text that does not end with the snapshot", () => {
    expect(panelExplanation("An unrelated reply.", panel)).toBe(
      "An unrelated reply.",
    );
  });
});
