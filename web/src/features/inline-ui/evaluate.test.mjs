import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { declare, displayString, evaluate, truthy } from "./evaluate.ts";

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

describe("declare", () => {
  const state = (name, value) => ({
    kind: "element",
    component: "State",
    props: { name: { op: "lit", value: name }, value },
  });
  const letNode = {
    kind: "element",
    component: "Let",
    props: {
      name: { op: "lit", value: "total" },
      value: {
        op: "binary",
        operator: "*",
        left: { op: "name", name: "seats" },
        right: { op: "lit", value: 2 },
      },
    },
  };

  test("evaluates State and Let in document order", () => {
    const scope = declare(
      [[state("seats", { op: "lit", value: 3 })], [letNode]],
      {},
    );
    expect(scope).toEqual({ seats: 3, total: 6 });
  });

  test("lets edited state win and recomputes what depends on it", () => {
    const scope = declare(
      [[state("seats", { op: "lit", value: 3 })], [letNode]],
      { seats: 10 },
    );
    expect(scope).toEqual({ seats: 10, total: 20 });
  });
});
