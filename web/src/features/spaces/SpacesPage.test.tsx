import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { SpacesPage } = await import("./SpacesPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("SpacesPage lists Spaces and calls toggle and uninstall endpoints", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let enabled = false;
  let installed = false;

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });

    if (url === "/api/spaces" && method === "GET") {
      return Response.json([
        {
          id: "coding",
          description: "Coding Space",
          installed,
          enabled,
          screens: enabled
            ? [
                {
                  id: "coding",
                  label: "Coding",
                  route: "/spaces/coding",
                  icon: "code",
                },
              ]
            : [],
          error: null,
        },
      ]);
    }
    if (url === "/api/spaces/coding/toggle" && method === "POST") {
      const parsed = JSON.parse(body ?? "{}");
      enabled = Boolean(parsed.enabled);
      if (enabled) installed = true;
      return Response.json({
        id: "coding",
        description: "Coding Space",
        installed,
        enabled,
        screens: enabled
          ? [
              {
                id: "coding",
                label: "Coding",
                route: "/spaces/coding",
                icon: "code",
              },
            ]
          : [],
        error: null,
      });
    }
    if (url === "/api/spaces/coding/uninstall" && method === "POST") {
      installed = false;
      return Response.json({
        id: "coding",
        backup: "/tmp/data.db.pre-uninstall-coding",
      });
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
          <MemoryRouter>
            <SpacesPage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    expect(host.textContent).toContain("coding");
    const enableBtn = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("Enable"),
    );
    expect(enableBtn).toBeDefined();

    await act(async () => enableBtn!.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    expect(host.textContent).toContain("Open Coding");
    const disableBtn = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("Disable"),
    );
    expect(disableBtn).toBeDefined();

    await act(async () => disableBtn!.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    const uninstallBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Uninstall"),
    );
    expect(uninstallBtn).toBeDefined();

    await act(async () => uninstallBtn!.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    expect(host.textContent).toContain("/tmp/data.db.pre-uninstall-coding");
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/coding/toggle" && call.method === "POST",
      ),
    ).toBe(true);
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/coding/uninstall" &&
          call.method === "POST",
      ),
    ).toBe(true);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});
