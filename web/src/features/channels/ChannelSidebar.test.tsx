import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { Link, MemoryRouter, useLocation } = await import("react-router-dom");
const { SidebarProvider } = await import("@/components/ui/sidebar");
const { ChannelSidebar } = await import("./ChannelSidebar");
const realFetch = globalThis.fetch;
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});
function Location() {
  return <output>{useLocation().pathname}</output>;
}
test("Home lists Telegram conversations separately and navigates back to Main chat", async () => {
  globalThis.fetch = (async (input: RequestInfo | URL) =>
    new Response(
      JSON.stringify(
        String(input) === "/api/conversations"
          ? {
              items: [
                {
                  id: "tg-one",
                  title: "Telegram chat 123456",
                  source: "telegram",
                },
                { id: "other", title: "Other desktop", source: "desktop" },
                { id: "tg-two", title: "Telegram group", source: "telegram" },
              ],
            }
          : {
              state: "paired",
              paired_users: [
                {
                  user_id: 123456,
                  display_name: "Team Telegram",
                  username: null,
                },
              ],
            },
      ),
    )) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () => {
      root.render(
        <MemoryRouter initialEntries={["/chat"]}>
          <QueryClientProvider client={client}>
            <SidebarProvider>
              <ChannelSidebar />
              <Location />
            </SidebarProvider>
          </QueryClientProvider>
        </MemoryRouter>,
      );
    });
    for (let i = 0; i < 50 && !host.textContent?.includes("Team Telegram"); i++)
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain("Team Telegram");
    expect(host.textContent).toContain("Telegram group");
    expect(host.textContent).not.toContain("Other desktop");
    expect(host.querySelector('a[href="/chat/telegram"]')).toBeNull();
    const link = [...host.querySelectorAll("a")].find((a) =>
      a.textContent?.includes("Team Telegram"),
    )!;
    await act(async () => link.click());
    expect(host.querySelector("output")?.textContent).toBe(
      "/chat/telegram/tg-one",
    );
    expect(link.getAttribute("aria-current")).toBe("page");
    await act(async () =>
      [...host.querySelectorAll("a")]
        .find((a) => a.textContent?.includes("Main chat"))!
        .click(),
    );
    expect(host.querySelector("output")?.textContent).toBe("/chat");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});

test("Telegram view reads only its selected channel and rejects a desktop conversation", async () => {
  const { TelegramPage } = await import("./TelegramPage");
  const { Routes, Route } = await import("react-router-dom");
  const reads: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    reads.push(path);
    if (path.startsWith("/api/runs?"))
      return Response.json({
        items: [
          {
            id: "tg-run",
            title: "Telegram answer trace",
            state: "completed",
            model: "test",
            error: null,
            traceId: "tg-trace",
          },
        ],
      });
    if (path === "/api/traces/tg-trace") {
      const span = {
        spanId: "tg-trace",
        parentSpanId: null,
        kind: "request",
        name: "Telegram answer",
        status: "ok",
        conversationId: "tg-one",
        startedAt: "2026-11-04T00:00:00Z",
        durationMs: 1000,
      };
      return Response.json({
        traceId: "tg-trace",
        root: { span, children: [] },
        spans: [span],
      });
    }
    return new Response(
      JSON.stringify(
        path === "/api/conversations"
          ? {
              items: [
                { id: "tg-one", title: "Team", source: "telegram" },
                { id: "desktop", title: "Main", source: "desktop" },
              ],
            }
          : {
              id: "tg-one",
              latestMetrics: {
                provider: "openai",
                model: "test",
                promptTokens: 700,
                completionTokens: 0,
                totalTokens: 700,
                contextTokens: 700,
                limitTokens: 1000,
              },
              messages: [
                {
                  id: "user-1",
                  role: "user",
                  content: "Hello from Telegram",
                  created_at: "2026-11-04T00:00:00Z",
                },
                {
                  id: "intermediate",
                  role: "assistant",
                  content: "Checking projects now.",
                  tool_calls: [{ name: "bash" }],
                  created_at: "2026-11-04T00:00:00Z",
                },
                {
                  id: "m1",
                  role: "assistant",
                  content: "Telegram-only answer",
                  created_at: "2026-11-04T00:00:00Z",
                },
              ],
              activeRun: null,
            },
      ),
    );
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter initialEntries={["/chat/telegram/tg-one"]}>
          <QueryClientProvider client={client}>
            <LinkToDesktop />
            <Routes>
              <Route path="/chat/telegram/:id" element={<TelegramPage />} />
            </Routes>
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("Telegram-only answer");
      i++
    )
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain("Telegram-only answer");
    expect(host.textContent).not.toContain("Checking projects now.");
    expect(
      host.querySelector('[aria-label="Telegram: Hello from Telegram"]'),
    ).not.toBeNull();
    expect(
      host.querySelector('[aria-label="RushDino: Telegram-only answer"]'),
    ).not.toBeNull();
    expect(host.querySelector("textarea")).toBeNull();
    expect(
      host.querySelector('aside[aria-label="Telegram session details"]'),
    ).not.toBeNull();
    expect(host.textContent).toContain("70.0% used");
    expect(host.textContent).toContain("Agent trace");
    for (let i = 0; i < 50 && !reads.includes("/api/traces/tg-trace"); i++)
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain("Telegram answer trace");
    expect(reads).toContain(
      "/api/runs?conversationId=tg-one&kind=assistant&limit=5",
    );
    expect(reads).toContain("/api/traces/tg-trace");
    expect(reads.some((path) => path.includes("conversationId=desktop"))).toBe(
      false,
    );
    const toggle = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Hide session details"]',
    )!;
    await act(async () => toggle.click());
    expect(
      host.querySelector('aside[aria-label="Telegram session details"]'),
    ).toBeNull();
    expect(reads).toContain("/api/conversations/tg-one");
    await act(async () => host.querySelector<HTMLAnchorElement>("a")!.click());
    expect(host.textContent).toContain("Channel not found");
    expect(reads).not.toContain("/api/conversations/desktop");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});

function LinkToDesktop() {
  return <Link to="/chat/telegram/desktop">Invalid channel</Link>;
}

test("a saved bot token can be reused without replacing credentials when Telegram is disabled", async () => {
  const { ChannelsSettings } = await import("./ChannelsSettings");
  const writes: string[] = [];
  let paired = false;
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    let body: unknown;
    if (init?.method === "POST") {
      writes.push(path);
      paired = true;
      body = {
        deep_link: "https://t.me/saved_bot?start=pair",
        expires_at: "2099-01-01T00:00:00Z",
        bot_username: "saved_bot",
      };
    } else if (path === "/api/credentials")
      body = { telegram_bot_token: "***" };
    else if (path === "/api/telegram/status")
      body = {
        enabled: false,
        state: "disabled",
        bot_username: null,
        last_error: null,
      };
    else if (path.startsWith("/api/channels/telegram/metrics"))
      body = {
        totals: {
          receivedMessages: 0,
          replies: 0,
          activeConversations: 0,
          activeParticipants: 0,
          failedRuns: 0,
          pendingReplies: 0,
          llmCalls: 0,
          promptTokens: 0,
          completionTokens: 0,
          estimatedCostUsd: null,
          unpricedCalls: 0,
          avgResponseMs: null,
        },
      };
    else
      body = {
        state: paired ? "pending" : "idle",
        expires_at: "2099-01-01T00:00:00Z",
        paired_users: [],
      };
    return new Response(JSON.stringify(body));
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ChannelsSettings />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("Enable and pair");
      i++
    )
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain(
      "Your bot token is saved. Telegram is currently turned off.",
    );
    expect(host.querySelector<HTMLInputElement>("input")?.value).toBe("");
    await act(async () =>
      [...host.querySelectorAll("button")]
        .find((b) => b.textContent === "Enable and pair")!
        .click(),
    );
    for (
      let i = 0;
      i < 50 && !host.querySelector('a[href^="https://t.me/"]');
      i++
    )
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(writes).toEqual(["/api/telegram/pairing"]);
    expect(host.querySelector('a[href^="https://t.me/"]')).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});

test("returning to Telegram opens its existing conversation instead of the connection form", async () => {
  const { TelegramPage } = await import("./TelegramPage");
  const { Routes, Route } = await import("react-router-dom");
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    return new Response(
      JSON.stringify(
        path === "/api/conversations"
          ? {
              items: [
                {
                  id: "telegram-old",
                  title: "Existing Telegram chat",
                  source: "telegram",
                },
              ],
            }
          : path === "/api/telegram/status"
            ? { enabled: true, state: "connected", bot_username: "saved_bot" }
            : path === "/api/credentials"
              ? { telegram_bot_token: "***" }
              : {
                  state: "paired",
                  paired_users: [
                    { display_name: "Operator", username: "operator" },
                  ],
                },
      ),
    );
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter initialEntries={["/chat/telegram"]}>
          <QueryClientProvider client={client}>
            <Routes>
              <Route path="/chat/telegram" element={<TelegramPage />} />
              <Route path="/chat/telegram/:id" element={<Location />} />
            </Routes>
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (let i = 0; i < 50 && !host.querySelector("output"); i++)
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.querySelector("output")?.textContent).toBe(
      "/chat/telegram/telegram-old",
    );
    expect(host.querySelector("input")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});

test("a connected bot with pending account pairing explains the remaining step after refresh", async () => {
  const { TelegramPage } = await import("./TelegramPage");
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    return new Response(
      JSON.stringify(
        path === "/api/conversations"
          ? { items: [] }
          : path === "/api/telegram/status"
            ? { enabled: true, state: "connected", bot_username: "saved_bot" }
            : path === "/api/credentials"
              ? { telegram_bot_token: "***" }
              : { state: "pending", paired_users: [] },
      ),
    );
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <TelegramPage />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("Finish connecting Telegram");
      i++
    )
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain("Finish connecting Telegram");
    expect(host.textContent).toContain(
      "Finish pairing your Telegram account in Settings → Channels. Existing bot credentials stay saved.",
    );
    expect(host.querySelector("input")).toBeNull();
    expect(
      host.querySelector('a[href="/settings?section=channels"]'),
    ).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
