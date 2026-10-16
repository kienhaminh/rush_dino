import { describe, expect, test } from "bun:test";
import { money, pricedCost } from "./format";

describe("pricedCost", () => {
  test("says the price is unavailable when no request was priced", () => {
    expect(pricedCost(0, 3, 3)).toEqual({
      value: "Price unavailable",
      note: "3 unpriced",
    });
  });

  test("keeps the partial total and counts unpriced requests", () => {
    expect(pricedCost(0.5, 2, 5)).toEqual({
      value: money(0.5),
      note: "2 unpriced",
    });
  });

  test("shows the total alone when every request is priced", () => {
    expect(pricedCost(1.25, 0, 4)).toEqual({ value: money(1.25), note: null });
    expect(pricedCost(0, 0, 0)).toEqual({ value: money(0), note: null });
  });
});
