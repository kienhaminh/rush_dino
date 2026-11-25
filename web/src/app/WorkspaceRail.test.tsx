import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { settingsKeys } = await import("@/features/settings/api");
const { SidebarToggle, WorkspaceRail } = await import("./WorkspaceRail");
type Props = React.ComponentProps<typeof WorkspaceRail>;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(overrides: Partial<Props> = {}) {
  const calls: string[] = [];
  const props: Props = {
    open: false,
    onPeek: (show) => calls.push(show ? "peek" : "unpeek"),
    homeActive: false,
    brainActive: false,
    items: [
      { to: "/spaces/coding", label: "Coding", icon: "code", active: true },
      { to: "/spaces", label: "Spaces", icon: "spaces", active: false },
    ],
    settingsActive: false,
    connection: "connected",
    ...overrides,
  };
  const host = document.body.appendChild(document.createElement("div"));
  const queryClient = new QueryClient();
  queryClient.setQueryData(settingsKeys.profiles, []);
  await act(async () =>
    createRoot(host).render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter>
          <WorkspaceRail {...props} />
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  const byLabel = (label: string) =>
    host.querySelector<HTMLElement>(`[aria-label="${label}"]`);
  return { host, calls, byLabel };
}

test("every destination is an icon link named for screen readers", async () => {
  const { byLabel } = await render();
  expect(byLabel("RushDino home")?.tagName).toBe("A");
  expect(byLabel("Home")?.tagName).toBe("A");
  expect(byLabel("Brain")?.tagName).toBe("A");
  expect(byLabel("Settings")?.tagName).toBe("A");
  expect(byLabel("Settings")?.getAttribute("role")).toBeNull();
  expect(byLabel("Home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("Brain")?.getAttribute("href")).toBe("/brain");
  expect(byLabel("Coding")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Spaces")?.getAttribute("aria-current")).toBeNull();
  expect(byLabel("Settings")?.getAttribute("href")).toBe("/settings");
  expect(byLabel("RushDino home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("RushDino home")?.querySelector("img")).not.toBeNull();
  expect(byLabel("Search workspace")).toBeNull();
  expect(byLabel("Show sidebar")).toBeNull();
  expect(byLabel("Hide sidebar")).toBeNull();
});

test("hovering Home peeks at the sidebar while it is closed", async () => {
  const { byLabel, calls } = await render();
  const home = byLabel("Home")!;
  await act(async () => {
    home.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    home.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
  });
  expect(calls).toEqual(["peek", "unpeek"]);
  {
    const { byLabel, calls } = await render({ open: true });
    await act(async () => {
      byLabel("Home")!.dispatchEvent(
        new MouseEvent("mouseover", { bubbles: true }),
      );
    });
    expect(calls).toEqual([]);
  }
});

test("the sidebar toggle pins the sidebar and reports its state", async () => {
  const calls: string[] = [];
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <SidebarToggle open onToggle={() => calls.push("toggle")} />,
    ),
  );
  const toggle = host.querySelector<HTMLElement>(
    '[aria-label="Hide sidebar"]',
  )!;
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  await act(async () => toggle.click());
  expect(calls).toEqual(["toggle"]);
});

test("Brain sits right under Home in the rail", async () => {
  const { host, byLabel } = await render({ brainActive: true });
  const links = [...host.querySelectorAll("nav a")].map((el) =>
    el.getAttribute("aria-label"),
  );
  expect(links.slice(0, 3)).toEqual(["RushDino home", "Home", "Brain"]);
  expect(byLabel("Brain")?.getAttribute("aria-current")).toBe("page");
});
