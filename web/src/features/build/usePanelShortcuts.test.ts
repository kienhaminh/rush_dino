import { expect, test } from "bun:test";
import { applyShortcut, panelShortcut } from "./usePanelShortcuts";
import { readPanelState, type SessionPanelState } from "./useSessionPanelState";

const key = (code: string, mods: Partial<Record<string, boolean>> = {}) => ({
  code,
  key: "",
  ctrlKey: false,
  altKey: false,
  shiftKey: true,
  metaKey: false,
  ...mods,
});

test("Control+Shift on macOS and Alt+Shift elsewhere; Command chords stay the browser's", () => {
  expect(panelShortcut(key("Digit2", { ctrlKey: true }), true)).toEqual({
    kind: "tab",
    index: 1,
  });
  expect(panelShortcut(key("Digit2", { altKey: true }), true)).toBeNull();
  expect(panelShortcut(key("Digit2", { altKey: true }), false)).toEqual({
    kind: "tab",
    index: 1,
  });
  expect(panelShortcut(key("Digit2", { ctrlKey: true }), false)).toBeNull();
  expect(
    panelShortcut(key("Digit2", { ctrlKey: true, metaKey: true }), true),
  ).toBeNull();
  expect(
    panelShortcut(key("Digit2", { ctrlKey: true, shiftKey: false }), true),
  ).toBeNull();
  const mac = (code: string) =>
    panelShortcut(key(code, { ctrlKey: true }), true);
  expect(mac("BracketLeft")).toEqual({ kind: "step", by: -1 });
  expect(mac("BracketRight")).toEqual({ kind: "step", by: 1 });
  expect(mac("KeyW")).toEqual({ kind: "close" });
  expect(mac("Period")).toEqual({ kind: "toggle" });
  expect(mac("Digit0")).toBeNull();
  // An event without a physical key code falls back to the key it typed.
  const typed = (k: string) =>
    panelShortcut({ ...key("", { ctrlKey: true }), key: k }, true);
  expect(typed(">")).toEqual({ kind: "toggle" });
  expect(typed("#")).toEqual({ kind: "tab", index: 2 });
  expect(typed("x")).toBeNull();
});

const withPages: SessionPanelState = {
  ...readPanelState(null),
  pages: ["a", "b"],
  tab: "page:a",
};

test("shortcuts pick the nth tab, step around the strip and close only a page tab", () => {
  expect(applyShortcut(withPages, { kind: "tab", index: 5 })).toEqual({
    tab: "page:b",
  });
  expect(applyShortcut(withPages, { kind: "tab", index: 6 })).toBeNull();
  expect(
    applyShortcut({ ...withPages, tab: "overview" }, { kind: "step", by: -1 }),
  ).toEqual({ tab: "page:b" });
  expect(
    applyShortcut({ ...withPages, tab: "page:b" }, { kind: "step", by: 1 }),
  ).toEqual({ tab: "overview" });
  expect(applyShortcut(withPages, { kind: "close" })).toEqual({
    pages: ["b"],
    tab: "processes",
  });
  expect(
    applyShortcut({ ...withPages, tab: "files" }, { kind: "close" }),
  ).toBeNull();
});

test("a stored panel is read field by field, falling back where it is wrong", () => {
  expect(readPanelState("not json").tab).toBe("overview");
  const state = readPanelState(
    JSON.stringify({
      tab: "page:x",
      pages: ["x", "x", 3, ""],
      filesMode: "weird",
      filePath: "README.md",
    }),
  );
  expect(state).toMatchObject({
    tab: "page:x",
    pages: ["x"],
    filesMode: "all",
    filePath: "README.md",
  });
  expect(readPanelState(JSON.stringify({ tab: "page:missing" })).tab).toBe(
    "overview",
  );
});
