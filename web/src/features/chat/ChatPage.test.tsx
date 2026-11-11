import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register({ url: "http://localhost:5173" });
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

for (const status of [400, 500, 0]) {
  test(`send outcome ${status} survives remount with skills and newer draft intact`, async () => {
    sessionStorage.clear();
    sessionStorage.setItem(
      "rushdino-web-draft-v2",
      JSON.stringify({
        version: 2,
        text: "Keep this send",
        selectedSkills: ["research"],
      }),
    );
    const sent: unknown[] = [];
    let settle!: () => void;
    const response = new Promise<void>((resolve) => {
      settle = resolve;
    });
    let recorded = false;
    globalThis.fetch = (async (
      input: RequestInfo | URL,
      init?: RequestInit,
    ) => {
      const path = String(input);
      if (path === "/api/runs" && init?.method === "POST") {
        sent.push(JSON.parse(String(init.body)));
        if (sent.length === 1) {
          await response;
          if (!status) throw new TypeError("Failed to fetch");
          return new Response(JSON.stringify({ error: "Submission failed" }), {
            status,
          });
        }
        return new Response(JSON.stringify({ id: "retry", state: "running" }));
      }
      const body =
        path === "/api/conversations/desktop"
          ? {
              id: "desktop",
              messages: recorded
                ? [
                    {
                      id: "saved",
                      role: "user",
                      content: "Keep this send",
                      created_at: new Date().toISOString(),
                    },
                  ]
                : [],
              activeRun: null,
              pendingInputRequests: [],
            }
          : path === "/api/profiles"
            ? [{ id: "p", name: "Profile" }]
            : path === "/api/config"
              ? { agent: {} }
              : path === "/api/mcp/status"
                ? []
                : { items: [] };
      return new Response(JSON.stringify(body));
    }) as typeof fetch;
    const client = new QueryClient({
      defaultOptions: {
        queries: { retry: false },
        mutations: { retry: 1, retryDelay: 0 },
      },
    });
    const host = document.body.appendChild(document.createElement("div"));
    const root = createRoot(host);
    const render = () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ChatPage />
          </QueryClientProvider>
        </MemoryRouter>,
      );
    const button = (label: string) =>
      [...host.querySelectorAll("button")].find((b) => b.textContent === label);
    try {
      await act(async () => render());
      await waitFor(() => {
        const send = host.querySelector<HTMLButtonElement>(
          '[aria-label="Send message"]',
        );
        return !!send && !send.disabled;
      });
      await act(async () =>
        host
          .querySelector<HTMLButtonElement>('[aria-label="Send message"]')!
          .click(),
      );
      await waitFor(() => sent.length === 1);
      await act(async () => {
        const textarea = host.querySelector("textarea")!;
        Object.getOwnPropertyDescriptor(
          HTMLTextAreaElement.prototype,
          "value",
        )!.set!.call(textarea, "Newer draft");
        textarea.dispatchEvent(new Event("input", { bubbles: true }));
      });
      await act(async () => root.render(null));
      if (status === 500) {
        await act(async () => render());
        await waitFor(
          () => !!host.querySelector('[aria-label="You: Keep this send"]'),
        );
        expect(host.textContent).toContain("Sending…");
        expect(button("Retry")).toBeUndefined();
        expect(sent.length).toBe(1);
      }
      await act(async () => {
        settle();
        await response;
      });
      await act(async () => render());
      await waitFor(
        () => !!host.querySelector('[aria-label="You: Keep this send"]'),
      );
      expect(host.querySelector("textarea")!.value).toBe("Newer draft");
      expect(sent.length).toBe(1);
      await waitFor(() => !!button("Retry"));
      await act(async () => button("Retry")!.click());
      if (status !== 400) {
        expect(sent.length).toBe(1);
        expect(host.textContent).toContain("may already have been sent");
        await act(async () => button("Send again anyway")!.click());
      }
      await waitFor(() => sent.length === 2);
      expect(sent[1]).toEqual(sent[0]);
      expect(sent[1]).toEqual({
        message: "Keep this send",
        skillNames: ["research"],
        conversationId: "desktop",
      });
      expect(host.querySelector("textarea")!.value).toBe("Newer draft");
      recorded = true;
      await act(async () => {
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(() => !host.textContent?.includes("Sending…"));
      await act(async () => root.render(null));
      await act(async () => render());
      expect(button("Retry")).toBeUndefined();
      expect(host.querySelector("textarea")!.value).toBe("Newer draft");
    } finally {
      settle();
      await act(async () => root.unmount());
      client.clear();
      host.remove();
      sessionStorage.clear();
    }
  });
}

for (const [state, dismiss] of [
  ["sending", false],
  ["admitted", false],
  ["failed", false],
  ["failed", true],
] as const) {
  test(`${dismiss ? "dismisses" : "restores"} ${state} submission without resending or losing the newer draft`, async () => {
    sessionStorage.clear();
    sessionStorage.setItem(
      "rushdino-web-draft-v2",
      JSON.stringify({
        version: 2,
        text: "New draft",
        selectedSkills: ["new-skill"],
      }),
    );
    sessionStorage.setItem(
      "rushdino-web-pending-send-v1",
      JSON.stringify({
        id: `restored-${state}`,
        state,
        body: { message: "Original", skillNames: ["original-skill"] },
        createdAt: "2026-11-01T00:00:00Z",
        previousIds: ["old"],
        ...(state === "admitted" && {
          run: { id: "run", state: "running", traceId: "trace" },
        }),
      }),
    );
    let recorded = false;
    let posts = 0;
    globalThis.fetch = (async (
      input: RequestInfo | URL,
      init?: RequestInit,
    ) => {
      if (init?.method === "POST") posts++;
      const path = String(input);
      const body =
        path === "/api/conversations/desktop"
          ? {
              id: "desktop",
              messages: [
                {
                  id: "old",
                  role: "user",
                  content: "Original",
                  created_at: "2026-10-01T00:00:00Z",
                },
                ...(recorded
                  ? [
                      {
                        id: "new",
                        role: "user",
                        content: "Original",
                        traceId: "trace",
                        created_at: "2026-11-01T00:00:00Z",
                      },
                    ]
                  : []),
              ],
              activeRun: null,
              pendingInputRequests: [],
            }
          : path === "/api/profiles"
            ? [{ id: "p", name: "Profile" }]
            : path === "/api/config"
              ? { agent: {} }
              : path === "/api/mcp/status"
                ? []
                : { items: [] };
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
              <ChatPage />
            </QueryClientProvider>
          </MemoryRouter>,
        ),
      );
      await waitFor(() => host.textContent?.includes("Retry") === true);
      expect(posts).toBe(0);
      expect(host.querySelector("textarea")!.value).toBe("New draft");
      expect(
        host.querySelector('[aria-label="Selected skills"]')?.textContent,
      ).toContain("new-skill");
      expect(host.textContent).toContain(
        state === "failed" ? "Not sent" : "Not confirmed",
      );
      if (dismiss) {
        const send = () =>
          host.querySelector<HTMLButtonElement>('[aria-label="Send message"]')!;
        expect(send().disabled).toBe(true);
        const dismiss = [...host.querySelectorAll("button")].find(
          (button) => button.textContent === "Dismiss",
        );
        expect(dismiss).toBeDefined();
        await act(async () => dismiss!.click());
        await waitFor(() => !send().disabled);
        expect(
          sessionStorage.getItem("rushdino-web-pending-send-v1"),
        ).toBeNull();
        expect(host.querySelector("textarea")!.value).toBe("New draft");
        expect(
          host.querySelector('[aria-label="Selected skills"]')?.textContent,
        ).toContain("new-skill");
        expect(posts).toBe(0);
        return;
      }
      recorded = true;
      await act(async () => {
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(
        () => sessionStorage.getItem("rushdino-web-pending-send-v1") === null,
      );
      expect(host.textContent).not.toContain("Retry");
      expect(posts).toBe(0);
    } finally {
      await act(async () => root.unmount());
      client.clear();
      host.remove();
      sessionStorage.clear();
    }
  });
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
