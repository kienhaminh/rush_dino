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
  const actions = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  const chosen: string[] = [];
  await act(async () =>
    createRoot(host).render(
      <PageActionsSlot.Provider value={{ actions, controls: null }}>
        <BoardListSwitch value="list" onChange={(v) => chosen.push(v)} />
      </PageActionsSlot.Provider>,
    ),
  );
  expect(host.textContent).toBe("");
  const radios = [...actions.querySelectorAll<HTMLElement>('[role="radio"]')];
  expect(radios.map((r) => r.textContent)).toEqual(["Board", "List"]);
  expect(radios.map((r) => r.querySelector("svg") !== null)).toEqual([
    true,
    true,
  ]);
  expect(radios[1]!.getAttribute("aria-checked")).toBe("true");
  await act(async () => radios[0]!.click());
  expect(chosen).toEqual(["board"]);
});
