import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { BoardListSwitch } = await import("./BoardListSwitch");
const { PageActionsSlot } = await import("@/components/pageActionsSlot");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("a page that needs it gets Board and List in the title bar", async () => {
  for (const value of ["board", "list"] as const) {
    const actions = document.body.appendChild(document.createElement("div"));
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    const chosen: string[] = [];
    try {
      await act(async () =>
        root.render(
          <PageActionsSlot.Provider value={{ actions, controls: null }}>
            <BoardListSwitch value={value} onChange={(v) => chosen.push(v)} />
          </PageActionsSlot.Provider>,
        ),
      );
      expect(host.textContent).toBe("");
      const group = actions.querySelector('[data-slot="toggle-group"]')!;
      expect(group.getAttribute("aria-label")).toBe("Layout");
      const buttons = [
        ...actions.querySelectorAll<HTMLElement>("button[aria-pressed]"),
      ];
      const selected = value === "board" ? 0 : 1;
      expect(buttons.map((r) => r.textContent)).toEqual(["Board", "List"]);
      expect(buttons.map((r) => r.querySelector("svg") !== null)).toEqual([
        true,
        true,
      ]);
      expect(buttons.map((r) => r.getAttribute("aria-pressed"))).toEqual(
        value === "board" ? ["true", "false"] : ["false", "true"],
      );
      expect(buttons.map((r) => r.tabIndex)).toEqual([0, -1]);
      await act(async () => buttons[selected]!.click());
      expect(chosen).toEqual([]);
      expect(buttons[selected]!.getAttribute("aria-pressed")).toBe("true");
      await act(async () => buttons[1 - selected]!.click());
      expect(chosen).toEqual([value === "board" ? "list" : "board"]);
    } finally {
      await act(async () => root.unmount());
      host.remove();
      actions.remove();
    }
  }
});
