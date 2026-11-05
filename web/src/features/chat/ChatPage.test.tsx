import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider, onlineManager } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ChatPage } = await import("./ChatPage");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 100; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error("Timed out waiting for chat state");
}

for (const state of ["failed", "aborted"] as const) {
  test(`${state} run before ledger persistence leaves the message retryable`, async () => {
    sessionStorage.clear();
    sessionStorage.setItem(
      "rushdino-web-draft-v2",
      JSON.stringify({ version: 2, text: "Try this", selectedSkills: [] }),
    );
    const sent: unknown[] = [];
    const oldRun = {
      id: "old",
      state: "failed",
      error: "Old failure",
      title: "old",
      model: "model",
    };
    const submitted = {
      id: "new",
      state: "running",
      error: null,
      title: "new",
      model: "model",
    };
    let latest = oldRun;
    let activeRun: typeof submitted | null = null;
    let runsReads = 0;
    globalThis.fetch = (async (
      input: RequestInfo | URL,
      init?: RequestInit,
    ) => {
      const path = String(input);
      let body: unknown;
      if (path === "/api/conversations/desktop")
        body = {
          id: "desktop",
          messages: [],
          activeRun,
          pendingInputRequests: [],
        };
      else if (path.startsWith("/api/runs?")) {
        runsReads++;
        body = { items: [latest] };
      } else if (path === "/api/runs" && init?.method === "POST") {
        sent.push(JSON.parse(String(init.body)));
        body = submitted;
      } else if (path === "/api/mcp/status") body = [];
      else if (path === "/api/profiles")
        body = [{ id: "profile", name: "Profile", provider: "openai" }];
      else if (path === "/api/config")
        body = {
          chat_model_choice: { profile_id: "profile", model: "model" },
          agent: {},
        };
      else body = { items: [] };
      return new Response(JSON.stringify(body), { status: 200 });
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
              <ChatPage />
            </QueryClientProvider>
          </MemoryRouter>,
        ),
      );
      const sendButton = () =>
        host.querySelector<HTMLButtonElement>('[aria-label="Send message"]');
      await waitFor(() => !!sendButton() && !sendButton()!.disabled);
      expect(host.querySelector('[aria-label="Security level"]')).toBeNull();
      await act(async () => sendButton()!.click());
      await waitFor(
        () =>
          sent.length === 1 &&
          runsReads >= 2 &&
          !!host.querySelector('[aria-label="You: Try this"]'),
      );
      await waitFor(() => !!host.textContent?.includes("Sending…"));
      expect(sent[0]).toEqual({
        message: "Try this",
        skillNames: [],
        conversationId: "desktop",
      });
      expect(host.textContent).not.toContain("Not sent · Old failure");
      activeRun = submitted;
      await act(async () => {
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(
        () => !!host.querySelector('[aria-label="RushDino is working"]'),
      );
      expect(host.textContent).not.toContain("Sending…");
      expect(
        [...host.querySelectorAll("button")].some(
          (button) => button.textContent === "Retry",
        ),
      ).toBe(false);
      latest = {
        ...submitted,
        state,
        error: state === "failed" ? "New failure" : null,
      };
      activeRun = null;
      await act(async () => {
        await client.invalidateQueries({ queryKey: ["runs", "desktop"] });
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(() =>
        [...host.querySelectorAll("button")].some(
          (button) => button.textContent === "Retry",
        ),
      );
      expect(host.textContent).toContain(
        state === "failed"
          ? "New failure"
          : "Run ended before the message was saved",
      );
      const retry = [...host.querySelectorAll("button")].find(
        (button) => button.textContent === "Retry",
      )!;
      await act(async () => retry.click());
      await waitFor(() => sent.length === 2);
      expect(sent[1]).toEqual(sent[0]);
    } finally {
      await act(async () => root.unmount());
      client.clear();
      host.remove();
      sessionStorage.clear();
    }
  });
}

test("connection recovery keeps the draft and retries failed chat dependencies", async () => {
  sessionStorage.clear();
  sessionStorage.setItem(
    "rushdino-web-draft-v2",
    JSON.stringify({
      version: 2,
      text: "Keep my draft",
      selectedSkills: [],
    }),
  );
  let unavailable = false;
  const reads = new Map<string, number>();
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    reads.set(path, (reads.get(path) ?? 0) + 1);
    if (unavailable) throw new TypeError("Failed to fetch");
    const body =
      path === "/api/conversations/desktop"
        ? {
            id: "desktop",
            messages: [],
            activeRun: null,
            pendingInputRequests: [],
          }
        : path === "/api/profiles"
          ? [{ id: "profile", name: "Profile", provider: "openai" }]
          : path === "/api/config"
            ? { agent: {} }
            : path === "/api/mcp/status"
              ? []
              : { items: [] };
    return new Response(JSON.stringify(body), { status: 200 });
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
            <ChatPage />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    const send = () =>
      host.querySelector<HTMLButtonElement>('[aria-label="Send message"]');
    await waitFor(() => !!send() && !send()!.disabled);
    await act(async () => onlineManager.setOnline(false));
    await waitFor(
      () => !!host.textContent?.includes("Chat is temporarily offline"),
    );
    expect(send()!.disabled).toBe(true);
    expect(host.querySelector("textarea")?.value).toBe("Keep my draft");
    await act(async () => onlineManager.setOnline(true));
    unavailable = true;
    await act(async () => {
      await client.invalidateQueries();
    });
    await waitFor(
      () => !!host.textContent?.includes("Chat is temporarily offline"),
    );
    expect(host.textContent).not.toContain("Something went wrong");
    expect(send()!.disabled).toBe(true);
    expect(host.querySelector("textarea")?.value).toBe("Keep my draft");
    const counts = new Map(reads);
    unavailable = false;
    const retry = [...host.querySelectorAll("button")].find((b) =>
      b.textContent?.includes("Reconnect"),
    );
    expect(retry).toBeDefined();
    await act(async () => retry!.click());
    await waitFor(
      () =>
        !host.textContent?.includes("Chat is temporarily offline") &&
        !send()!.disabled,
    );
    for (const path of [
      "/api/conversations/desktop",
      "/api/config",
      "/api/profiles",
    ])
      expect(reads.get(path)!).toBeGreaterThan(counts.get(path)!);
    expect(host.querySelector("textarea")?.value).toBe("Keep my draft");
  } finally {
    await act(async () => root.unmount());
    onlineManager.setOnline(true);
    client.clear();
    host.remove();
  }
});
