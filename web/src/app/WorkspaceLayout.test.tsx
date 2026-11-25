import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { WorkspaceLayout } = await import("./WorkspaceLayout");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("the shell keeps Background work without a global autonomy control or request", async () => {
  const originalFetch = globalThis.fetch;
  const paths: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    paths.push(path);
    const data =
      path === "/api/profiles"
        ? []
        : path === "/api/background-runs"
          ? { items: [] }
          : path === "/api/spaces"
              ? [
                  {
                    id: "coding",
                    description: "Coding space",
                    installed: true,
                    enabled: true,
                    screens: [
                      {
                        id: "coding-home",
                        label: "Coding",
                        route: "/spaces/coding",
                        icon: "code",
                      },
                    ],
                    error: null,
                  },
                ]
              : path === "/api/agents"
                ? {
                    items: [
                      {
                        id: "coding-architect",
                        name: "Coding Architect",
                        description: "Architecture specialist",
                        emoji: "🧱",
                        workspace: "/tmp/coding-architect.md",
                        mood: "focused",
                        spaceOwner: "coding",
                      },
                    ],
                  }
                : path.startsWith("/api/team-activity")
                  ? { items: [], nextCursor: null }
                  : {};
    return Response.json(data);
  }) as typeof fetch;
  try {
    for (const page of ["brain", "chat", "settings"]) {
      const client = new QueryClient({
        defaultOptions: { queries: { retry: false, gcTime: 0 } },
      });
      const host = document.body.appendChild(document.createElement("div"));
      const root = createRoot(host);
      try {
        await act(async () => {
          root.render(
            <QueryClientProvider client={client}>
              <MemoryRouter initialEntries={[`/${page}`]}>
                <Routes>
                  <Route element={<WorkspaceLayout />}>
                    <Route path="*" element={<p>Page content</p>} />
                  </Route>
                </Routes>
              </MemoryRouter>
            </QueryClientProvider>,
          );
        });
        expect(host.textContent).toContain("Page content");
        expect(host.querySelector('[aria-label="Master switch"]')).toBeNull();
        expect(host.textContent).not.toContain("Autonomous work is off");
        const background = host.querySelector<HTMLButtonElement>(
          '[aria-label="Background work"]',
        );
        if (page === "chat") {
          await act(async () => {
            await new Promise((resolve) => setTimeout(resolve, 15));
          });
          const rail = host.querySelector('nav[aria-label="Workspace shortcuts"]');
          const railLinks = [...(rail?.querySelectorAll("a") ?? [])].map((el) =>
            el.getAttribute("aria-label"),
          );
          expect(railLinks).toEqual([
            "RushDino home",
            "Home",
            "Brain",
            "Coding",
            "Spaces",
            "Settings",
          ]);
          expect(rail?.querySelector('[aria-label="Search workspace"]')).toBeNull();
          expect(rail?.querySelector('[aria-label="Agents"]')).toBeNull();
          expect(rail?.querySelector('[aria-label="Learning"]')).toBeNull();
          const sidebar = host.querySelector('[aria-label="Home bots workspace"]');
          expect(sidebar?.textContent).not.toContain("Catalog");
          expect(sidebar?.textContent).not.toContain("Learning");
          expect(sidebar?.textContent).not.toContain("Main starts alone");
          expect(sidebar?.textContent).not.toContain("Manage bots");
          expect(sidebar?.querySelector(".home-bots-section-label")).toBeNull();
          expect(sidebar?.querySelector('button[aria-label="New bot"]')).not.toBeNull();
          expect(
            host.querySelector('[aria-label="Dino · Main bot"]')?.getAttribute("href"),
          ).toBe("/chat");
          expect(
            host.querySelector('[aria-label="Peer bots"]')?.textContent,
          ).toContain("Coding Architect");
        }
        if (page === "brain") {
          expect(background).not.toBeNull();
          await act(async () => background!.click());
          await act(async () => {
            await new Promise((resolve) => setTimeout(resolve, 10));
          });
          expect(
            document.querySelector('[role="dialog"]')?.textContent,
          ).toContain("No background work yet");
          await act(async () => {
            document
              .querySelector<HTMLButtonElement>(
                '[aria-label="Close background work"]',
              )!
              .click();
          });
        } else {
          expect(background).toBeNull();
        }
      } finally {
        await act(async () => root.unmount());
        host.remove();
        client.clear();
      }
    }
    expect(paths).toContain("/api/background-runs");
    expect(paths.some((path) => path.includes("kill-switch"))).toBe(false);
    expect(paths.some((path) => path.includes("pending-skill-reviews"))).toBe(false);
  } finally {
    globalThis.fetch = originalFetch;
  }
});
