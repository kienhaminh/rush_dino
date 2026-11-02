import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } = await import("@tanstack/react-query");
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
    onSearch: () => calls.push("search"),
    homeActive: false,
    projectsActive: false,
    items: [
      { to: "/inbox", label: "Tasks", icon: "list", active: true },
      { to: "/agents", label: "Agents", icon: "agents", active: false },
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
  expect(byLabel("Settings")?.tagName).toBe("A");
  expect(byLabel("Settings")?.getAttribute("role")).toBeNull();
  expect(byLabel("Home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("Tasks")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Agents")?.getAttribute("aria-current")).toBeNull();
  expect(byLabel("Settings")?.getAttribute("href")).toBe("/settings");
});

test("Projects sits right under Home", async () => {
  const { host, byLabel } = await render({ projectsActive: true });
  expect(host.querySelector('[data-slot="separator"]')).not.toBeNull();
  const links = [...host.querySelectorAll("nav > a, nav > button")].map((e) =>
    e.getAttribute("aria-label"),
  );
  expect(links.slice(0, 3)).toEqual(["RushDino home", "Home", "Projects"]);
  expect(byLabel("Projects")?.getAttribute("href")).toBe("/projects");
  expect(byLabel("Projects")?.getAttribute("aria-current")).toBe("page");
});

test("hovering Projects peeks at the sidebar while it is closed", async () => {
  const { byLabel, calls } = await render();
  const projects = byLabel("Projects")!;
  await act(async () => {
    byLabel("Home")!.dispatchEvent(
      new MouseEvent("mouseover", { bubbles: true }),
    );
    projects.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    projects.dispatchEvent(new MouseEvent("mouseout", { bubbles: true }));
  });
  expect(calls).toEqual(["peek", "unpeek"]);
});

test("hovering Projects does nothing while the sidebar is pinned open", async () => {
  const { byLabel, calls } = await render({ open: true });
  await act(async () => {
    byLabel("Projects")!.dispatchEvent(
      new MouseEvent("mouseover", { bubbles: true }),
    );
  });
  expect(calls).toEqual([]);
});

test("the rail opens on the RushDino logo, with no sidebar toggle", async () => {
  const { byLabel } = await render();
  expect(byLabel("RushDino home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("RushDino home")?.querySelector("img")).not.toBeNull();
  expect(byLabel("Show sidebar")).toBeNull();
  expect(byLabel("Hide sidebar")).toBeNull();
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

test("search opens quick navigation", async () => {
  const { byLabel, calls } = await render();
  await act(async () => byLabel("Search workspace")!.click());
  expect(calls).toEqual(["search"]);
});
