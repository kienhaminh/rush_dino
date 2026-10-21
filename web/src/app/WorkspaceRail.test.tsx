import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { WorkspaceRail } = await import("./WorkspaceRail");
type Props = React.ComponentProps<typeof WorkspaceRail>;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(overrides: Partial<Props> = {}) {
  const calls: string[] = [];
  const props: Props = {
    open: false,
    onToggle: () => calls.push("toggle"),
    onPeek: (show) => calls.push(show ? "peek" : "unpeek"),
    onSearch: () => calls.push("search"),
    homeActive: false,
    items: [
      { to: "/inbox", label: "Agent inbox", icon: "list", active: true },
      { to: "/agents", label: "Agents", icon: "agents", active: false },
    ],
    settingsActive: false,
    connection: "connected",
    ...overrides,
  };
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <MemoryRouter>
        <WorkspaceRail {...props} />
      </MemoryRouter>,
    ),
  );
  const byLabel = (label: string) =>
    host.querySelector<HTMLElement>(`[aria-label="${label}"]`);
  return { host, calls, byLabel };
}

test("every destination is an icon link named for screen readers", async () => {
  const { byLabel } = await render();
  expect(byLabel("Home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("Agent inbox")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Agents")?.getAttribute("aria-current")).toBeNull();
  expect(byLabel("Settings")?.getAttribute("href")).toBe("/settings");
});

test("hovering Home peeks at the sidebar while it is closed", async () => {
  const { byLabel, calls } = await render();
  const home = byLabel("Home")!;
  await act(async () => {
    home.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    home.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
  });
  expect(calls).toEqual(["peek", "unpeek"]);
});

test("hovering Home does nothing while the sidebar is pinned open", async () => {
  const { byLabel, calls } = await render({ open: true });
  await act(async () => {
    byLabel("Home")!.dispatchEvent(
      new MouseEvent("mouseover", { bubbles: true }),
    );
  });
  expect(calls).toEqual([]);
});

test("the toggle pins the sidebar and reports its state", async () => {
  const { byLabel, calls } = await render({ open: true });
  const toggle = byLabel("Hide sidebar")!;
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  await act(async () => toggle.click());
  expect(calls).toEqual(["toggle"]);
});

test("search opens quick navigation", async () => {
  const { byLabel, calls } = await render();
  await act(async () => byLabel("Search workspace")!.click());
  expect(calls).toEqual(["search"]);
});
