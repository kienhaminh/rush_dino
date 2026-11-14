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
      path === "/api/dreams/pending-skill-reviews"
        ? { proposals: [] }
        : path === "/api/profiles"
          ? []
          : path === "/api/background-runs"
            ? { items: [] }
            : {};
    return Response.json(data);
  }) as typeof fetch;
  try {
    for (const page of ["agents", "chat", "settings"]) {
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
        if (page === "agents") {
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
  } finally {
    globalThis.fetch = originalFetch;
  }
});
