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
  const buttons = [
    ...host.querySelectorAll<HTMLElement>("button[aria-pressed]"),
  ];
  return { host, chosen, buttons };
}

test("the switch is a named toggle group marking the current view", async () => {
  const { host, buttons } = await render("board");
  const group = host.querySelector('[data-slot="toggle-group"]')!;
  expect(group.getAttribute("aria-label")).toBe("Layout");
  expect(buttons.map((r) => r.textContent)).toEqual(["Board", "List"]);
  expect(buttons.map((r) => r.getAttribute("aria-pressed"))).toEqual([
    "true",
    "false",
  ]);
  expect(buttons.map((r) => r.tabIndex)).toEqual([0, -1]);
});

test("clicking a view chooses it", async () => {
  const { buttons, chosen } = await render("board");
  await act(async () => buttons[1]!.click());
  expect(chosen).toEqual(["list"]);
});

test("clicking the selected view cannot clear the layout", async () => {
  const { buttons, chosen } = await render("list");
  await act(async () => buttons[1]!.click());
  expect(chosen).toEqual([]);
  expect(buttons[1]!.getAttribute("aria-pressed")).toBe("true");
});
