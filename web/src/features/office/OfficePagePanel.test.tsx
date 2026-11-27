import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { OfficePagePanel } = await import("./OfficePagePanel");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 80 && !check(); i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
  }
}

test("the page panel shows a bot's page and saves the operator's edits", async () => {
  const originalFetch = globalThis.fetch;
  const now = new Date().toISOString();
  const page = {
    id: "p1",
    parentId: null,
    section: "team",
    title: "Weekly report",
    trashed: false,
    createdBy: "main",
    createdAt: now,
    updatedAt: now,
    properties: {},
    blocks: [{ id: "b1", type: "paragraph", text: "Shipped Office" }],
    conversationId: null,
  };
  const patches: unknown[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/agents") {
      return Response.json({ items: [{ id: "main", name: "Dino" }] });
    }
    if (url === "/api/spaces/office/pages") {
      return Response.json({ items: [page] });
    }
    if (url === "/api/spaces/office/pages/p1" && init?.method === "PATCH") {
      const body = JSON.parse(String(init.body));
      patches.push(body);
      return Response.json({ ...page, ...body });
    }
    if (url === "/api/spaces/office/pages/p1") return Response.json(page);
    return new Response("", { status: 404 });
  }) as typeof fetch;

  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  let closed = false;
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider
          client={
            new QueryClient({ defaultOptions: { queries: { retry: false } } })
          }
        >
          <MemoryRouter>
            <OfficePagePanel pageId="p1" onClose={() => (closed = true)} />
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() => Boolean(host.textContent?.includes("Shipped Office")));
    expect(host.textContent).toContain("Written by Dino");
    expect(
      host
        .querySelector('a[aria-label="Open in Office"]')
        ?.getAttribute("href"),
    ).toBe("/spaces/office/p1");

    const title = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Page title"]',
    )!;
    const setter = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(title, "Weekly report, week 48");
      title.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await waitFor(() => patches.length > 0);
    expect(patches).toEqual([{ title: "Weekly report, week 48" }]);

    const close = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Close"]',
    )!;
    await act(async () => close.click());
    expect(closed).toBe(true);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("the page panel says why it shows no page", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url === "/api/agents") return Response.json({ items: [] });
    if (url === "/api/spaces/office/pages") return Response.json({ items: [] });
    return Response.json({ error: "unknown office page" }, { status: 404 });
  }) as typeof fetch;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider
          client={
            new QueryClient({ defaultOptions: { queries: { retry: false } } })
          }
        >
          <MemoryRouter>
            <OfficePagePanel pageId="gone" onClose={() => {}} />
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() =>
      Boolean(host.textContent?.includes("This page no longer exists.")),
    );
    expect(host.textContent).toContain("This page no longer exists.");
    expect(host.querySelector('textarea[aria-label="Page title"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
