import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { useSidebarPeek } = await import("./useSidebarPeek");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

type Peek = ReturnType<typeof useSidebarPeek>;

async function mount(props: { open: boolean; here: string }) {
  let current!: Peek;
  function Probe(p: { open: boolean; here: string }) {
    current = useSidebarPeek(p.open, p.here, 0);
    return null;
  }
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(<Probe {...props} />));
  return {
    get: () => current,
    rerender: (next: { open: boolean; here: string }) =>
      act(async () => root.render(<Probe {...next} />)),
  };
}

const wait = () => act(() => new Promise((r) => setTimeout(r, 5)));

test("a closed sidebar slides only for the toggle, never after a peek", async () => {
  const view = await mount({ open: false, here: "/agents" });
  expect(view.get().hideNow).toBe(false);
  await act(async () => view.get().peek(true));
  expect(view.get().peeking).toBe(true);
  await act(async () => view.get().peek(false));
  await wait();
  expect(view.get().peeking).toBe(false);
  expect(view.get().hideNow).toBe(true);
});

test("following a link ends the peek at once", async () => {
  const view = await mount({ open: false, here: "/agents" });
  await act(async () => view.get().peek(true));
  await view.rerender({ open: false, here: "/learning" });
  expect(view.get().peeking).toBe(false);
  expect(view.get().hideNow).toBe(true);
});

test("pinning the sidebar forgets the peek, so the next close slides", async () => {
  const view = await mount({ open: false, here: "/agents" });
  await act(async () => view.get().peek(true));
  await view.rerender({ open: true, here: "/agents" });
  await view.rerender({ open: false, here: "/agents" });
  expect(view.get().peeking).toBe(false);
  expect(view.get().hideNow).toBe(false);
});

test("Escape closes the peek", async () => {
  const view = await mount({ open: false, here: "/agents" });
  await act(async () => view.get().peek(true));
  await act(async () => {
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
  });
  expect(view.get().peeking).toBe(false);
  expect(view.get().hideNow).toBe(true);
});
