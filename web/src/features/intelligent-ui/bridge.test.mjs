import { describe, expect, test } from "bun:test";
import { maxPanelHeight, validPanelEvent } from "./bridge.ts";

const mount = {
  protocolVersion: 1,
  generationId: "generation-0000001",
  state: { filter: "all", sort: "name", reviewed: false },
  dark: false,
  panel: {
    panelId: "panel-1",
    dataBindings: {},
    actions: [],
  },
};

function event(type, body, eventId = 1) {
  return {
    protocolVersion: 1,
    panelId: "panel-1",
    generationId: "generation-0000001",
    eventId,
    type,
    body,
  };
}

describe("panel bridge events", () => {
  test.each([false, true])("accepts a content height (ready: %p)", (ready) => {
    expect(
      validPanelEvent(event("resize", { height: 412 }), mount, 0, ready),
    ).toBe(true);
  });

  test.each([
    { height: -1 },
    { height: 12.5 },
    { height: "412" },
    { height: maxPanelHeight + 1 },
    { height: 412, width: 300 },
    {},
  ])("rejects a malformed height: %j", (body) => {
    expect(validPanelEvent(event("resize", body), mount, 0, true)).toBe(false);
  });

  test("keeps event ids monotonic for resize", () => {
    expect(
      validPanelEvent(event("resize", { height: 10 }, 3), mount, 3, true),
    ).toBe(false);
  });

  test("still accepts ready once", () => {
    expect(validPanelEvent(event("ready", {}), mount, 0, false)).toBe(true);
    expect(validPanelEvent(event("ready", {}), mount, 0, true)).toBe(false);
  });
});
