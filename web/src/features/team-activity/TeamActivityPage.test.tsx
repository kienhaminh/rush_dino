import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { TeamActivityPage } = await import("./TeamActivityPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

test("the ?agent= link and the day toggles filter the activity request", async () => {
  const originalFetch = globalThis.fetch;
  const listed: URLSearchParams[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = new URL(String(input), "http://localhost");
    if (url.pathname === "/api/agents") {
      return Response.json({
        items: [
          {
            id: "scout",
            name: "Scout",
            description: "",
            emoji: "S",
            workspace: "/tmp/scout",
          },
        ],
      });
    }
    if (url.pathname === "/api/team-activity") {
      listed.push(url.searchParams);
      return Response.json({
        items: [
          {
            id: "m1",
            from_agent: "main",
            to_agent: "scout",
            content: "Audit the open PRs",
            read: false,
            created_at: new Date().toISOString(),
            state: "processing",
            reply_to_message_id: null,
            failure_reason: null,
          },
        ],
        nextCursor: null,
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
          <MemoryRouter initialEntries={["/team-activity?agent=scout"]}>
            <TeamActivityPage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await settle();

    expect(listed.at(-1)?.get("agent")).toBe("scout");
    expect(host.textContent).toContain("1 messages");
    expect(
      host.querySelector(
        '[aria-label^="Main to Scout"], [aria-label^="Dino to Scout"]',
      ),
    ).not.toBeNull();

    // The feed remounts per filter set, so look the toggle up each time.
    const today = () =>
      Array.from(host.querySelectorAll("button")).find(
        (btn) => btn.textContent?.trim() === "Today",
      )!;
    expect(today().getAttribute("aria-pressed")).toBe("false");
    await act(async () => today().click());
    await settle();
    expect(today().getAttribute("aria-pressed")).toBe("true");
    const day = listed.at(-1)?.get("date");
    expect(day).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(
      host.querySelector<HTMLInputElement>('[aria-label="Filter by day"]')!
        .value,
    ).toBe(day!);

    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('[aria-label="Clear day filter"]')!
        .click(),
    );
    await settle();
    expect(listed.at(-1)?.get("date")).toBeNull();
    expect(host.querySelector('[aria-label="Clear day filter"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});

test("a day replaces the time range, and any filter reads as no match", async () => {
  const originalFetch = globalThis.fetch;
  const listed: URLSearchParams[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = new URL(String(input), "http://localhost");
    if (url.pathname === "/api/team-activity") {
      listed.push(url.searchParams);
      return Response.json({ items: [], nextCursor: null });
    }
    return Response.json({ items: [] });
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const choose = async (trigger: string, label: string) => {
    await act(async () =>
      host.querySelector<HTMLElement>(`[aria-label="${trigger}"]`)!.click(),
    );
    const option = [
      ...document.querySelectorAll<HTMLElement>('[role="option"]'),
    ].find((item) => item.textContent === label)!;
    await act(async () => option.click());
    await settle();
  };
  const button = (text: string) =>
    Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.trim() === text,
    )!;
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/team-activity"]}>
            <TeamActivityPage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await settle();
    expect(host.textContent).toContain("No agent exchanges yet");

    await choose("Filter by time", "Last hour");
    expect(listed.at(-1)?.get("since")).not.toBeNull();

    await act(async () => button("Yesterday").click());
    await settle();
    expect(listed.at(-1)?.get("since")).toBeNull();
    expect(listed.at(-1)?.get("date")).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(
      host.querySelector('[aria-label="Filter by time"]')?.textContent,
    ).toContain("Any time");
    expect(host.textContent).toContain("No matching exchanges");

    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('[aria-label="Clear day filter"]')!
        .click(),
    );
    await settle();
    expect(host.textContent).toContain("No agent exchanges yet");

    await choose("Filter by message type", "Deliverables");
    expect(listed.at(-1)?.get("kind")).toBe("deliverable");
    expect(host.textContent).toContain("No matching exchanges");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});
