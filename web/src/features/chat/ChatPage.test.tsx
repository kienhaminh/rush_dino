import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register({ url: "http://localhost:5173" });
// These tests cover the diagnostic tools, which Developer mode shows.
localStorage.setItem("rushdino-web-developer-mode-v1", "on");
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

function jsonResponse(path: string, body: unknown) {
  if (path === "/api/conversations/desktop/updates") {
    const { messages, ...state } = body as import("./api").Conversation;
    body = {
      kind: "snapshot",
      cursor: crypto.randomUUID(),
      olderCursor: null,
      state,
      messages: messages.map((message, index) => ({
        message,
        order: {
          createdAtText: message.created_at,
          stream: 0,
          position: String(index),
        },
      })),
    };
  }
  return new Response(JSON.stringify(body));
}

test("busy chat steers the same run and preserves retry identity without a Stop control", async () => {
  sessionStorage.clear();
  sessionStorage.setItem(
    "rushdino-web-draft-v2",
    JSON.stringify({
      version: 2,
      text: "Use the other folder",
      selectedSkills: ["research"],
    }),
  );
  const run = {
    id: "live",
    state: "running",
    traceId: "trace",
    title: "Check",
    model: "model",
    error: null,
  };
  const posts: { path: string; body: Record<string, unknown> }[] = [];
  const messages: import("./api").Message[] = [];
  let resolve!: () => void;
  const barrier = new Promise<void>((done) => {
    resolve = done;
  });
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input).replace(/\?cursor=.*$/, "");
    if (init?.method === "POST") {
      posts.push({
        path,
        body: init.body ? JSON.parse(String(init.body)) : {},
      });
      if (path.endsWith("/steer") && posts.length === 1) {
        await barrier;
        throw new TypeError("Failed to fetch");
      }
      if (path.endsWith("/steer"))
        messages.push({
          id: "steered",
          role: "user",
          content: "Use the other folder",
          traceId: "trace",
          created_at: new Date().toISOString(),
        });
      return new Response(JSON.stringify(run));
    }
    const body =
      path === "/api/conversations/desktop/updates"
        ? { id: "desktop", messages, activeRun: run, pendingInputRequests: [] }
        : path === "/api/traces/trace"
          ? { traceId: "trace", root: null, spans: [] }
          : path === "/api/profiles"
            ? [{ id: "p", name: "Profile" }]
            : path === "/api/config"
              ? { agent: {} }
              : path === "/api/mcp/status"
                ? []
                : { items: [] };
    return jsonResponse(path, body);
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const button = (label: string) =>
    [...host.querySelectorAll("button")].find((b) => b.textContent === label);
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
      host.querySelector<HTMLButtonElement>('[aria-label="Steer Dino"]');
    await waitFor(() => !!send() && !send()!.disabled);
    expect(host.querySelector('[aria-label="Stop run"]')).toBeNull();
    await act(async () => {
      send()!.click();
      send()?.click();
    });
    await waitFor(() => posts.length === 1);
    expect(posts[0].path).toBe("/api/runs/live/steer");
    expect(posts[0].body.message).toBe("Use the other folder");
    expect(typeof posts[0].body.requestId).toBe("string");
    expect(Object.keys(posts[0].body).sort()).toEqual(["message", "requestId"]);
    await act(async () => {
      resolve();
      await barrier;
    });
    await waitFor(() => !!button("Retry"));
    await act(async () => root.render(null));
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ChatPage />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    await waitFor(() => !!button("Retry"));
    expect(posts).toHaveLength(1);
    await act(async () => button("Retry")!.click());
    if (button("Send again anyway"))
      await act(async () => button("Send again anyway")!.click());
    await waitFor(() => posts.length === 2);
    expect(posts[1]).toEqual(posts[0]);
    await waitFor(
      () => sessionStorage.getItem("rushdino-web-pending-send-v1") === null,
    );
    expect(
      host.querySelectorAll('[aria-label="You: Use the other folder"]'),
    ).toHaveLength(1);
    expect(posts).toHaveLength(2);
    expect(posts.every((post) => post.path === "/api/runs/live/steer")).toBe(
      true,
    );
  } finally {
    resolve();
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    sessionStorage.clear();
  }
});

test("same-run bubbles arrive while work continues and completion adds no finish bubble", async () => {
  sessionStorage.clear();
  const run = {
    id: "live",
    state: "running",
    traceId: "trace",
    title: "Check",
    model: "model",
    error: null,
  };
  const messages: import("./api").Message[] = [];
  let activeRun: typeof run | null = run;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input).replace(/\?cursor=.*$/, "");
    const body =
      path === "/api/conversations/desktop/updates"
        ? { id: "desktop", messages, activeRun, pendingInputRequests: [] }
        : path === "/api/traces/trace"
          ? { traceId: "trace", root: null, spans: [] }
          : path === "/api/profiles"
            ? [{ id: "p", name: "Profile" }]
            : path === "/api/config"
              ? { agent: {} }
              : path === "/api/mcp/status"
                ? []
                : { items: [] };
    return jsonResponse(path, body);
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const refresh = async () => {
    await act(async () => {
      await client.invalidateQueries({ queryKey: ["conversation", "desktop"] });
    });
  };
  const articles = () => [...host.querySelectorAll('[role="article"]')];
  const working = () =>
    host.querySelector('[aria-label="RushDino is working"]');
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
    await waitFor(() => !!working());
    expect(articles()).toHaveLength(0);
    messages.push({
      id: "u",
      role: "user",
      content: "Check both",
      created_at: "2026-11-13T10:00:00Z",
      traceId: "trace",
    });
    messages.push({
      id: "internal",
      role: "assistant",
      content: "Internal tool-call prose",
      created_at: "2026-11-13T10:00:00Z",
      tool_calls: [{ name: "bash" }],
    });
    for (const id of ["first", "second"]) {
      messages.push({
        id,
        role: "assistant",
        content: "Checking **now**.",
        created_at: "2026-11-13T10:00:01Z",
        traceId: "trace",
      });
      await refresh();
      await waitFor(() => articles().length === (id === "first" ? 2 : 3));
      expect(working()).not.toBeNull();
      expect(host.querySelector('[aria-label="Steer Dino"]')).not.toBeNull();
    }
    const before = articles();
    expect(before.map((article) => article.textContent)).toEqual([
      "Check both",
      "Checking now.",
      "Checking now.",
    ]);
    expect(
      before.map((article) =>
        article.closest('[data-slot="bubble"]')?.getAttribute("data-variant"),
      ),
    ).toEqual(["tinted", "default", "default"]);
    expect(
      host.querySelector('[data-consecutive="true"] [role="article"]'),
    ).toBe(before[2]);
    expect(host.textContent).not.toContain("Internal tool-call prose");
    activeRun = null;
    await refresh();
    await waitFor(() => !working());
    expect(articles()).toEqual(before);
    expect(
      host.querySelectorAll('[aria-label="Message actions"]'),
    ).toHaveLength(3);
    expect(document.querySelector('[role="dialog"]')).toBeNull();
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('[aria-label="Message actions"]')!
        .click(),
    );
    await waitFor(
      () =>
        !!document.body.querySelector('[aria-label="View message trace"]'),
    );
    await act(async () =>
      document.body
        .querySelector<HTMLElement>('[aria-label="View message trace"]')!
        .click(),
    );
    await waitFor(() => !!document.querySelector('[role="dialog"]'));
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
      "Trace",
    );
    await act(async () =>
      document
        .querySelector<HTMLButtonElement>('[aria-label="Close message trace"]')!
        .click(),
    );
    await waitFor(() => !document.querySelector('[role="dialog"]'));
    expect(articles()).toEqual(before);
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    sessionStorage.clear();
  }
});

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
      const path = String(input).replace(/\?cursor=.*$/, "");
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
        path === "/api/conversations/desktop/updates"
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
      return jsonResponse(path, body);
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
      const path = String(input).replace(/\?cursor=.*$/, "");
      const body =
        path === "/api/conversations/desktop/updates"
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
      return jsonResponse(path, body);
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
      const path = String(input).replace(/\?cursor=.*$/, "");
      let body: unknown;
      if (path === "/api/conversations/desktop/updates")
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
      else if (path === "/api/config") body = { agent: {} };
      else body = { items: [] };
      return jsonResponse(path, body);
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
    const path = String(input).replace(/\?cursor=.*$/, "");
    reads.set(path, (reads.get(path) ?? 0) + 1);
    if (unavailable) throw new TypeError("Failed to fetch");
    const body =
      path === "/api/conversations/desktop/updates"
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
    return jsonResponse(path, body);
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
    // Loopback hosts ignore browser navigator.onLine blips while the local server is reachable.
    await act(async () => onlineManager.setOnline(false));
    expect(host.textContent).not.toContain("Chat is temporarily offline");
    expect(send()!.disabled).toBe(false);
    expect(host.querySelector("textarea")?.value).toBe("Keep my draft");
    await act(async () => onlineManager.setOnline(true));
    unavailable = true;
    // First transient conversation failure with cached history stays calm (no offline flash).
    const firstCounts = new Map(reads);
    await act(async () => {
      await client.invalidateQueries();
    });
    await waitFor(
      () =>
        reads.get("/api/conversations/desktop/updates")! >
        firstCounts.get("/api/conversations/desktop/updates")!,
    );
    expect(host.textContent).not.toContain("Chat is temporarily offline");
    expect(send()!.disabled).toBe(false);

    // Second consecutive failure shows the offline banner and disables sending.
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
      "/api/conversations/desktop/updates",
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

test("background config and profiles refresh failures keep chat online when cached data exists", async () => {
  sessionStorage.clear();
  sessionStorage.setItem(
    "rushdino-web-draft-v2",
    JSON.stringify({
      version: 2,
      text: "Keep sending",
      selectedSkills: [],
    }),
  );
  let failMetadata = false;
  const reads = new Map<string, number>();
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input).replace(/\?cursor=.*$/, "");
    reads.set(path, (reads.get(path) ?? 0) + 1);
    if (failMetadata && (path === "/api/config" || path === "/api/profiles")) {
      throw new TypeError("Failed to fetch");
    }
    const body =
      path === "/api/conversations/desktop/updates"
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
    return jsonResponse(path, body);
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
    const beforeConfig = reads.get("/api/config") ?? 0;
    const beforeProfiles = reads.get("/api/profiles") ?? 0;
    failMetadata = true;
    await act(async () => {
      await client.invalidateQueries();
    });
    await waitFor(
      () =>
        (reads.get("/api/config") ?? 0) > beforeConfig &&
        (reads.get("/api/profiles") ?? 0) > beforeProfiles,
    );
    expect(host.textContent).not.toContain("Chat is temporarily offline");
    expect(send()!.disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});

test("failed main run does not render Reply stopped or composer error alert", async () => {
  sessionStorage.clear();
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input).replace(/\?cursor=.*$/, "");
    if (path === "/api/conversations/desktop/updates") {
      return jsonResponse(path, {
        messages: [
          {
            id: "u1",
            role: "user",
            content: "Run the check",
            created_at: "2026-11-28T11:00:00Z",
          },
        ],
        pendingInputRequests: [],
        latestMetrics: null,
        activeRun: null,
      });
    }
    if (path.startsWith("/api/runs")) {
      return jsonResponse(path, {
        items: [
          {
            id: "run-failed-1",
            state: "failed",
            traceId: "tr-1",
            title: "Run the check",
            model: "gpt-6.2-sol",
            error: "Command exited with code 1",
          },
        ],
      });
    }
    const body =
      path === "/api/profiles"
        ? [{ id: "p1", name: "Primary", model: "gpt-6.2-sol" }]
        : path === "/api/config"
          ? { agent: {} }
          : path === "/api/mcp/status"
            ? []
            : { items: [] };
    return jsonResponse(path, body);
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
    await waitFor(() => Boolean(host.textContent?.includes("Run the check")));
    expect(host.textContent).not.toContain("Reply stopped");
    expect(host.textContent).not.toContain("Command exited with code 1");
    expect(host.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
