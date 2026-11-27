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

test("the shell renders installed spaces in the rail, HomeBotsSidebar on /chat, and Background work on /brain", async () => {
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
                    id: "build",
                    description: "Build space",
                    installed: true,
                    enabled: true,
                    screens: [
                      {
                        id: "build-home",
                        label: "Build",
                        route: "/spaces/build",
                        icon: "code",
                      },
                    ],
                    error: null,
                  },
                ]
              : path === "/api/attention"
                ? { items: [{ id: "approval" }] }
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
        const background = host.querySelector<HTMLButtonElement>(
          '[aria-label="Background work"]',
        );
        if (page === "chat") {
          await act(async () => {
            await new Promise((resolve) => setTimeout(resolve, 15));
          });
          const rail = host.querySelector('nav[aria-label="Workspace shortcuts"]');
          expect(rail?.querySelector('a[aria-label="Build"]')?.getAttribute("href")).toBe(
            "/spaces/build",
          );
          const sidebar = host.querySelector('[aria-label="Home bots workspace"]');
          expect(sidebar?.querySelector('button[aria-label="New bot"]')).not.toBeNull();
          expect(sidebar?.querySelector('button[aria-label^="Attention"]')).toBeNull();
          const dino = sidebar?.querySelector('[aria-label="Dino · Main bot · Waiting on you"]');
          expect(
            dino?.getAttribute("href"),
          ).toBe("/chat");
          expect(dino?.querySelector('[data-status="waiting"]')).not.toBeNull();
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
  } finally {
    globalThis.fetch = originalFetch;
  }
});
