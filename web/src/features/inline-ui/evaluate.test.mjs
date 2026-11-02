import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { displayString, evaluate, truthy } from "./evaluate.ts";

const cases = JSON.parse(
  readFileSync(
    new URL(
      "../../../../crates/common/src/inline_ui/parity_cases.json",
      import.meta.url,
    ),
    "utf8",
  ),
);

describe("evaluate", () => {
  test("matches the server on every shared case", () => {
    expect(cases.length).toBeGreaterThan(40);
    for (const { source, expr, expected } of cases)
      expect([source, evaluate(expr, {})]).toEqual([source, expected]);
  });

  test("reads names from scope and treats unknown ones as null", () => {
    const expr = {
      op: "binary",
      operator: "*",
      left: { op: "name", name: "seats" },
      right: { op: "lit", value: 29 },
    };
    expect(evaluate(expr, { seats: 8 })).toBe(232);
    expect(evaluate(expr, {})).toBe(null);
  });

  test("shows values the way the fallback text does", () => {
    expect(displayString(3)).toBe("3");
    expect(displayString(null)).toBe("");
    expect(displayString([1, "a"])).toBe("1, a");
    expect(displayString(false)).toBe("false");
    expect(truthy([])).toBe(true);
    expect(truthy("")).toBe(false);
  });
});
