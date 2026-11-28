import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { OfficeSpacePage } = await import("./OfficeSpacePage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function flushUi(ms = 25) {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
  });
}

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 80 && !check(); i++) await flushUi();
}

function setValue(el: HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLTextAreaElement.prototype,
    "value",
  )!.set!;
  setter.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

test("Office installs, creates a page, saves edits and asks Main about the page", async () => {
  const originalFetch = globalThis.fetch;
  let installed = false;
  const now = new Date().toISOString();
  const pages: Record<string, unknown>[] = [];
  const calls: { url: string; method: string; body?: unknown }[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body =
      typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    calls.push({ url, method, body });
    if (url === "/api/spaces") {
      return Response.json(
        installed
          ? [
              {
                id: "office",
                installed: true,
                enabled: true,
                description: "Office",
                screens: [],
                error: null,
              },
            ]
          : [],
      );
    }
    if (url === "/api/spaces/install") {
      installed = true;
      return Response.json({ id: "office", installed: true, enabled: true });
    }
    if (url === "/api/agents") {
      return Response.json({ items: [{ id: "main", name: "Dino" }] });
    }
    if (url === "/api/spaces/office/pages" && method === "POST") {
      const created = {
        id: "p1",
        parentId: null,
        section: body.section,
        title: "",
        trashed: false,
        createdAt: now,
        updatedAt: now,
        properties: {},
        blocks: [],
        conversationId: null,
      };
      pages.push(created);
      return Response.json(created);
    }
    if (url === "/api/spaces/office/pages") {
      return Response.json({ items: pages });
    }
    if (url === "/api/spaces/office/pages/p1" && method === "PATCH") {
      Object.assign(pages[0]!, body, { updatedAt: now });
      return Response.json(pages[0]);
    }
    if (url === "/api/spaces/office/pages/p1") {
      return Response.json(pages[0]);
    }
    if (url === "/api/spaces/office/pages/p1/messages") {
      Object.assign(pages[0]!, { conversationId: "conv-1" });
      return Response.json({
        page: pages[0],
        run: { id: "run-1", state: "running", title: "", error: null },
      });
    }
    if (url.startsWith("/api/conversations/conv-1/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c",
        olderCursor: null,
        messages: [
          {
            message: {
              id: "m1",
              role: "user",
              content: "[Office page: p1 | Title: Release notes]\n\nShorter?",
              created_at: now,
            },
          },
          {
            message: {
              id: "m2",
              role: "assistant",
              content: "Here is a shorter intro.",
              created_at: now,
              tool_calls: [{ name: "office_get_page" }],
            },
          },
        ],
        state: { activeRun: null, pendingInputRequests: [] },
      });
    }
    if (url.startsWith("/api/conversations/")) {
      return new Response("", { status: 404 });
    }
    return new Response(`unexpected ${method} ${url}`, { status: 500 });
  }) as typeof fetch;

  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/spaces/office"]}>
            <Routes>
              <Route path="/spaces/office" element={<OfficeSpacePage />} />
              <Route
                path="/spaces/office/:pageId"
                element={<OfficeSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await waitFor(() => Boolean(host.textContent?.includes("Install Office")));
    const installButton = [...host.querySelectorAll("button")].find(
      (b) => b.textContent === "Install Office",
    )!;
    await act(async () => installButton.click());
    await waitFor(() => Boolean(host.textContent?.includes("No pages yet")));

    const newInTeam = host.querySelector<HTMLButtonElement>(
      'button[aria-label="New page in Team"]',
    )!;
    await act(async () => newInTeam.click());
    await waitFor(() =>
      Boolean(host.querySelector('textarea[aria-label="Page title"]')),
    );
    expect(
      calls.some(
        (c) =>
          c.url === "/api/spaces/office/pages" &&
          c.method === "POST" &&
          (c.body as { section: string }).section === "team",
      ),
    ).toBe(true);

    const title = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Page title"]',
    )!;
    await act(async () => setValue(title, "Release notes"));
    expect(host.textContent).toContain("Saving…");
    await waitFor(() =>
      calls.some((c) => c.method === "PATCH" && c.url.endsWith("/p1")),
    );
    const patch = calls.find((c) => c.method === "PATCH");
    expect(patch?.body).toEqual({ title: "Release notes" });

    const composer = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Ask Dino"]',
    )!;
    await act(async () => setValue(composer, "Shorter?"));
    const send = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send"]',
    )!;
    await act(async () => send.click());
    await waitFor(() =>
      Boolean(host.textContent?.includes("Here is a shorter intro.")),
    );
    const ask = calls.find((c) => c.url.endsWith("/p1/messages"));
    expect(ask?.body).toEqual({ message: "Shorter?" });
    // The operator sees their own words, without the page line.
    expect(host.textContent).toContain("Shorter?");
    expect(host.textContent).not.toContain("[Office page:");
    expect(host.textContent).toContain("office_get_page");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
