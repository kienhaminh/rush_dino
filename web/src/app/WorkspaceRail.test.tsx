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
const { WorkspaceRail } = await import("./WorkspaceRail");
type Props = React.ComponentProps<typeof WorkspaceRail>;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(overrides: Partial<Props> = {}) {
  const props: Props = {
    homeActive: false,
    brainActive: false,
    boardActive: false,
    spacesActive: false,
    items: [{ to: "/spaces/build", label: "Build", icon: "code", active: true }],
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
  return { host, byLabel };
}

test("every destination is an icon link named for screen readers and ordered around the divider", async () => {
  const { host, byLabel } = await render({
    brainActive: true,
    boardActive: true,
    spacesActive: false,
  });
  expect(byLabel("RushDino home")?.tagName).toBe("A");
  expect(byLabel("Home")?.tagName).toBe("A");
  expect(byLabel("Brain")?.tagName).toBe("A");
  expect(byLabel("Board")?.tagName).toBe("A");
  expect(byLabel("Spaces")?.tagName).toBe("A");
  expect(byLabel("Settings")?.tagName).toBe("A");
  expect(byLabel("Settings")?.getAttribute("role")).toBeNull();
  expect(byLabel("RushDino home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("Home")?.getAttribute("href")).toBe("/chat");
  expect(byLabel("Brain")?.getAttribute("href")).toBe("/brain");
  expect(byLabel("Board")?.getAttribute("href")).toBe("/board");
  expect(byLabel("Spaces")?.getAttribute("href")).toBe("/spaces");
  expect(byLabel("Settings")?.getAttribute("href")).toBe("/settings");
  expect(byLabel("RushDino home")?.querySelector("img")).not.toBeNull();
  expect(byLabel("Brain")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Board")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Build")?.getAttribute("aria-current")).toBe("page");
  expect(byLabel("Spaces")?.getAttribute("aria-current")).toBeNull();

  const links = [...host.querySelectorAll("nav a")].map((el) =>
    el.getAttribute("aria-label"),
  );
  expect(links.slice(0, 5)).toEqual([
    "RushDino home",
    "Home",
    "Brain",
    "Board",
    "Spaces",
  ]);

  const elements = [
    ...host.querySelectorAll('nav a, nav [data-slot="separator"]'),
  ];
  const dividerIndex = elements.findIndex(
    (el) => el.getAttribute("data-slot") === "separator",
  );
  const spacesIndex = elements.findIndex(
    (el) => el.getAttribute("aria-label") === "Spaces",
  );
  const buildIndex = elements.findIndex(
    (el) => el.getAttribute("aria-label") === "Build",
  );
  expect(dividerIndex).toBeGreaterThan(spacesIndex);
  expect(buildIndex).toBeGreaterThan(dividerIndex);
});

test("hides the divider when no extra installed spaces are present", async () => {
  const { host, byLabel } = await render({ items: [], spacesActive: true });
  expect(host.querySelector('nav [data-slot="separator"]')).toBeNull();
  expect(byLabel("Spaces")?.getAttribute("aria-current")).toBe("page");
  const links = [...host.querySelectorAll("nav a")].map((el) =>
    el.getAttribute("aria-label"),
  );
  expect(links).toEqual([
    "RushDino home",
    "Home",
    "Brain",
    "Board",
    "Spaces",
    "Settings",
  ]);
});
