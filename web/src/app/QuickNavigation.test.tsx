import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QuickNavigation } = await import("./QuickNavigation");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const originalFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = originalFetch;
});

function LocationEcho() {
  const { pathname } = useLocation();
  return <output data-testid="path">{pathname}</output>;
}

test("QuickNavigation lists and filters peer bots, enabled Spaces, and pages", async () => {
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/agents") {
      return Response.json({
        items: [
          {
            id: "projects-manager",
            name: "Projects Manager",
            description: "Coordinates deliverables",
            emoji: "🧭",
            workspace: "/tmp/projects-manager",
          },
        ],
      });
    }
    if (path === "/api/spaces") {
      return Response.json([
        {
          id: "coding",
          description: "Coding space",
          installed: true,
          enabled: true,
          screens: [
            {
              id: "coding",
              label: "Coding",
              route: "/spaces/coding",
              icon: "code",
            },
          ],
          error: null,
        },
      ]);
    }
    return Response.json({});
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat"]}>
            <Routes>
              <Route
                path="*"
                element={
                  <>
                    <LocationEcho />
                    <QuickNavigation onClose={() => {}} />
                  </>
                }
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });

    expect(document.body.textContent).toContain("Projects Manager");
    expect(document.body.textContent).toContain("Spaces");
    expect(document.body.textContent).not.toContain("Open Coding");

    const input = document.querySelector<HTMLInputElement>(
      'input[aria-label="Search bots, spaces, pages"]',
    )!;
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(input, "Projects");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 15));
    });

    expect(document.body.textContent).toContain("Projects Manager");
    const match = [...document.querySelectorAll('[role="option"]')].find(
      (node) => node.textContent?.includes("Projects Manager"),
    ) as HTMLElement | undefined;
    expect(match).toBeDefined();
    await act(async () => match!.click());
    expect(
      host.querySelector('[data-testid="path"]')?.textContent,
    ).toBe("/chat/projects-manager");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
