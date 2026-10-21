import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { HeaderViewSwitch } = await import("./HeaderViewSwitch");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const views = [
  { value: "board", label: "Board", icon: <svg /> },
  { value: "list", label: "List", icon: <svg /> },
] as const;

async function render(value: "board" | "list") {
  const chosen: string[] = [];
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <HeaderViewSwitch
        label="Layout"
        value={value}
        options={views}
        onChange={(v) => chosen.push(v)}
      />,
    ),
  );
  const radios = [...host.querySelectorAll<HTMLElement>('[role="radio"]')];
  return { host, chosen, radios };
}

test("the switch is a named radio group marking the current view", async () => {
  const { host, radios } = await render("board");
  const group = host.querySelector('[role="radiogroup"]')!;
  expect(group.getAttribute("aria-label")).toBe("Layout");
  expect(radios.map((r) => r.textContent)).toEqual(["Board", "List"]);
  expect(radios.map((r) => r.getAttribute("aria-checked"))).toEqual([
    "true",
    "false",
  ]);
  expect(radios.map((r) => r.tabIndex)).toEqual([0, -1]);
});

test("clicking a view chooses it", async () => {
  const { radios, chosen } = await render("board");
  await act(async () => radios[1]!.click());
  expect(chosen).toEqual(["list"]);
});

test("arrow keys move between views", async () => {
  const { radios, chosen } = await render("list");
  await act(async () => {
    radios[1]!.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }),
    );
  });
  expect(chosen).toEqual(["board"]);
});
