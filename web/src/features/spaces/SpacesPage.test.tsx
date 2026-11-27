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

test("SpacesPage starts empty, installs a package, toggles, and uninstalls", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let present = false;
  let enabled = false;
  let installed = false;

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });

    if (url === "/api/spaces/catalog" && method === "GET") {
      return Response.json([
        {
          id: "build",
          version: "0.2.0",
          description: "Session-driven multi-bot software build workspace.",
          source: "builtin:build",
        },
      ]);
    }
    if (url === "/api/spaces" && method === "GET") {
      return Response.json(
        present
          ? [
              {
                id: "build",
                version: "0.2.0",
                description:
                  "Session-driven multi-bot software build workspace.",
                installed,
                enabled,
                screens: enabled
                  ? [
                      {
                        id: "build-home",
                        label: "Build",
                        route: "/spaces/build",
                        icon: "code",
                      },
                    ]
                  : [],
                error: null,
              },
            ]
          : [],
      );
    }
    if (url === "/api/spaces/install" && method === "POST") {
      present = true;
      enabled = true;
      installed = true;
      return Response.json({
        id: "build",
        version: "0.2.0",
        description: "Session-driven multi-bot software build workspace.",
        installed,
        enabled,
        screens: [
          {
            id: "build-home",
            label: "Build",
            route: "/spaces/build",
            icon: "code",
          },
        ],
        error: null,
      });
    }
    if (url === "/api/spaces/build/toggle" && method === "POST") {
      const parsed = JSON.parse(body ?? "{}");
      enabled = Boolean(parsed.enabled);
      if (enabled) installed = true;
      return Response.json({
        id: "build",
        version: "0.2.0",
        description: "Session-driven multi-bot software build workspace.",
        installed,
        enabled,
        screens: enabled
          ? [
              {
                id: "build-home",
                label: "Build",
                route: "/spaces/build",
                icon: "code",
              },
            ]
          : [],
        error: null,
      });
    }
    if (url === "/api/spaces/build/uninstall" && method === "POST") {
      present = false;
      installed = false;
      return Response.json({
        id: "build",
        backup: "/tmp/data.db.pre-uninstall-build",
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

    expect(host.textContent).toContain("No Spaces installed");
    expect(host.textContent).toContain("Available Spaces");

    // The package source field opens from "Install from package".
    expect(
      host.querySelector('input[aria-label="Space package source"]'),
    ).toBeNull();
    const fromPackage = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Install from package"),
    );
    expect(fromPackage).toBeDefined();
    await act(async () => fromPackage!.click());

    const input = host.querySelector<HTMLInputElement>(
      'input[aria-label="Space package source"]',
    )!;
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(input, "./spaces/build");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    await act(async () => {
      input.form!.dispatchEvent(
        new Event("submit", { bubbles: true, cancelable: true }),
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    expect(host.textContent).toContain("Build");
    expect(host.textContent).toContain("v0.2.0");
    expect(host.textContent).toContain("Enabled");
    expect(host.textContent).toContain("Tables ready");
    const openLink = host.querySelector<HTMLAnchorElement>(
      'a[aria-label="Open Build"]',
    );
    expect(openLink?.getAttribute("href")).toBe("/spaces/build");
    // Uninstall is offered only while the Space is off.
    expect(
      Array.from(host.querySelectorAll("button")).some((btn) =>
        btn.textContent?.includes("Uninstall"),
      ),
    ).toBe(false);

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

    expect(host.textContent).toContain("/tmp/data.db.pre-uninstall-build");
    expect(host.textContent).toContain("No Spaces installed");
    expect(
      calls.some(
        (call) => call.url === "/api/spaces/install" && call.method === "POST",
      ),
    ).toBe(true);
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/toggle" && call.method === "POST",
      ),
    ).toBe(true);
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/uninstall" && call.method === "POST",
      ),
    ).toBe(true);

    // Clicking the built-in Build catalog card installs `builtin:build`.
    const installBuildBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Install Build"]',
    );
    expect(installBuildBtn).not.toBeNull();
    await act(async () => installBuildBtn!.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/install" &&
          call.method === "POST" &&
          call.body === JSON.stringify({ source: "builtin:build" }),
      ),
    ).toBe(true);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});

test("SpacesPage marks the Space named by ?space=", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url === "/api/spaces") {
      return Response.json([
        {
          id: "notes",
          description: "Notes",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        },
        {
          id: "build",
          description: "Build",
          installed: true,
          enabled: false,
          screens: [],
          error: "migration 2 failed",
        },
      ]);
    }
    if (url === "/api/spaces/catalog") return Response.json([]);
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
          <MemoryRouter initialEntries={["/spaces?space=notes"]}>
            <SpacesPage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    const current = host.querySelector('[aria-current="true"]');
    expect(current?.textContent).toContain("Notes");
    expect(host.textContent).toContain("migration 2 failed");
    // Only shows what the catalogue returns: no Available section when empty.
    expect(host.textContent).not.toContain("Available Spaces");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});
