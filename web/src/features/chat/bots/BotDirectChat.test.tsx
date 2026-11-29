import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import type { Window as HappyWindow } from "happy-dom";

GlobalRegistrator.register({ url: "http://127.0.0.1:5193" });
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { ChatPage } = await import("../ChatPage");
const { AsyncContent } = await import("@/components/AsyncContent");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 120; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
  }
  throw new Error("Timed out waiting for bot direct chat");
}

function button(container: ParentNode, label: string) {
  return [...container.querySelectorAll("button")].find(
    (candidate) => candidate.textContent?.trim() === label,
  )!;
}

test("narrow direct chat opens bot details and routines, then assigns work", async () => {
  const posts: { path: string; body: Record<string, unknown> }[] = [];
  const messages = [
    {
      id: "m1",
      from_agent: "operator",
      to_agent: "coding-architect",
      content: "Trace the failing auth test.",
      read: true,
      created_at: "2026-11-25T03:00:00Z",
      state: "processed",
      reply_to_message_id: null,
      failure_reason: null,
    },
    {
      id: "m2",
      from_agent: "coding-architect",
      to_agent: "coding-builder",
      content: "Please patch web_host.rs line 42.",
      read: true,
      created_at: "2026-11-25T03:01:00Z",
      state: "processed",
      reply_to_message_id: null,
      failure_reason: null,
    },
    {
      id: "m3",
      from_agent: "coding-architect",
      to_agent: "operator",
      content: "Traced the browser session check and handed off the fix.",
      read: true,
      created_at: "2026-11-25T03:02:00Z",
      state: "processed",
      reply_to_message_id: null,
      failure_reason: null,
    },
  ];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (init?.method === "POST" && path === "/api/agents/coding-architect/assign") {
      const body = init.body ? JSON.parse(String(init.body)) : {};
      posts.push({ path, body });
      messages.push({
        id: "m4",
        from_agent: "operator",
        to_agent: "coding-architect",
        content: String(body.message ?? ""),
        read: false,
        created_at: "2026-11-25T03:03:00Z",
        state: "pending",
        reply_to_message_id: null,
        failure_reason: null,
      });
      return Response.json({
        assignmentId: "a1",
        agentId: "coding-architect",
        agentName: "Coding Architect",
        conversationId: "inbox-coding-architect",
        from: "operator",
        to: "coding-architect",
        message: String(body.message ?? ""),
      });
    }
    if (path === "/api/agents") {
      return Response.json({
        items: [
          {
            id: "coding-architect",
            name: "Coding Architect",
            description: "Designs repository architecture and implementation specs.",
            emoji: "🧱",
            workspace: "/tmp/coding-architect.md",
            tools: "read, glob, grep, message_agent",
            claimTags: "architecture, review",
            rules: "Always cite exact file paths.\nCoordinate reviews before shipping.",
            owns: "Architecture specs and root-cause traces",
            antiJobs: "Never edits files directly",
            oversight: "review",
            proofRequirements: "Exact file paths and line citations",
            spaceOwner: "coding",
            modelTier: "deep",
            mood: "focused",
            activeTask: "Tracing web_host.rs",
          },
        ],
      });
    }
    if (path.startsWith("/api/team-activity")) {
      return Response.json({ items: messages, nextCursor: null });
    }
    if (path.startsWith("/api/agent-loops")) {
      return Response.json({
        items: [
          {
            id: "loop-1",
            agentId: "coding-architect",
            name: "Daily PR scan",
            prompt: "Summarize open branches",
            intervalSecs: 3600,
            enabled: true,
            createdAt: "2026-11-25T00:00:00Z",
            updatedAt: "2026-11-25T00:00:00Z",
          },
        ],
      });
    }
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path.startsWith("/api/runs")) {
      return Response.json({ items: [] });
    }
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c1",
        olderCursor: null,
        messages: [],
        state: {
          pendingInputRequests: [],
          latestMetrics: null,
          activeRun: null,
        },
      });
    }
    return Response.json({});
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const { happyDOM } = window as unknown as HappyWindow;
  const viewport = { width: window.innerWidth, height: window.innerHeight };
  try {
    happyDOM.setViewport({ width: 390, height: 844 });
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat/coding-architect"]}>
            <Routes>
              <Route path="/chat/:agentId" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() => Boolean(host.textContent?.includes("Trace the failing auth test.")));

    const handoff = host.querySelector<HTMLAnchorElement>('a[href="/chat/coding-builder"]');
    expect(handoff?.textContent).toBe("coding-builder");
    expect(handoff?.parentElement?.textContent).toStartWith("Messaged");
    expect(button(host, "Hand off")).toBeUndefined();
    const pill = host.querySelector<HTMLButtonElement>('[aria-controls="chat-runtime-status"]')!;
    expect(pill.getAttribute("aria-expanded")).toBe("false");
    await act(async () => pill.click());
    const sheet = document.querySelector('[role="dialog"]#chat-runtime-status')!;
    expect(sheet.textContent).toContain("Space: coding");
    expect(sheet.textContent).toContain("Managed by the coding Space.");
    expect(button(sheet, "Edit bot")).toBeUndefined();
    expect(button(sheet, "Edit contract")).toBeUndefined();

    await act(async () => button(sheet, "Create a routine").click());
    const routines = () => document.querySelector('[role="dialog"]:not(#chat-runtime-status)');
    await waitFor(() => Boolean(routines()?.textContent?.includes("Daily PR scan")));
    await act(async () => routines()?.querySelector<HTMLButtonElement>('[aria-label="Close dialog"]')!.click());
    expect(pill.getAttribute("aria-expanded")).toBe("true");
    await act(async () => sheet.querySelector<HTMLButtonElement>('[aria-label="Close panel"]')!.click());
    expect(pill.getAttribute("aria-expanded")).toBe("false");

    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Message Coding Architect"]',
    )!;
    const setter = Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(textarea, "Verify fix with cargo test");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const sendButton = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send message to Coding Architect"]',
    )!;
    await act(async () => sendButton.click());
    await waitFor(() => posts.length === 1);
    expect(posts[0]).toEqual({
      path: "/api/agents/coding-architect/assign",
      body: { message: "Verify fix with cargo test" },
    });
  } finally {
    await act(async () => root.unmount());
    happyDOM.setViewport(viewport);
    host.remove();
    client.clear();
  }
});

test("AsyncContent guides operators when browser session is missing", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <AsyncContent
          pending={false}
          error={new Error("No browser session: open a launch link")}
          retry={() => {}}
        >
          <div>Hidden</div>
        </AsyncContent>,
      ),
    );
    expect(host.textContent).toContain("Open with a launch link");
    expect(host.textContent).toContain("rushdino open --url");
    expect(host.textContent).toContain("Copy command");
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

test("Main chat omits Context when Developer mode is off and shows two starter buttons", async () => {
  localStorage.removeItem("rushdino-web-developer-mode-v1");
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path === "/api/mcp/status") return Response.json([]);
    if (path === "/api/system/capabilities") return Response.json({ localClis: [] });
    if (path.startsWith("/api/runs") || path.startsWith("/api/background-runs")) {
      return Response.json({ items: [] });
    }
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c1",
        olderCursor: null,
        messages: [],
        state: {
          pendingInputRequests: [],
          latestMetrics: null,
          activeRun: null,
        },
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
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat"]}>
            <Routes>
              <Route path="/chat" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() => Boolean(host.textContent?.includes("Talk to Dino")));

    expect(host.textContent).not.toContain("Compact session");
    const starterButtons = host.querySelectorAll(
      '[aria-label="Conversation start"] button',
    );
    expect(starterButtons.length).toBe(2);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("Dino Work starts with Attention and the bot pill reopens a closed panel", async () => {
  const suggestionKey = "rushdino-web-hide-bot-suggestions-v1";
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/attention") {
      return Response.json({ items: [{ id: "approval", kind: "approval", severity: "high", title: "Approve the plan", detail: "A decision is due." }] });
    }
    if (path === "/api/tasks") {
      return Response.json({ items: Array.from({ length: 7 }, (_, index) => ({ id: `task-${index}`, title: `Board task ${index}`, status: "in_progress", assignedAgent: "scout" })) });
    }
    if (path === "/api/agents") return Response.json({ items: [{ id: "scout", name: "Scout" }] });
    if (path === "/api/profiles") return Response.json([]);
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({ kind: "snapshot", cursor: "c1", olderCursor: null, messages: [], state: { pendingInputRequests: [] } });
    }
    return Response.json({ items: [] });
  }) as typeof fetch;

  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () => root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/chat"]}>
          <Routes>
            <Route path="/chat" element={<ChatPage />} />
            <Route path="/board" element={<h1>Board destination</h1>} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    ));
    const pill = host.querySelector<HTMLButtonElement>('[aria-controls="chat-runtime-status"]')!;
    const work = () => host.querySelector('section[aria-label="Work"]')!;
    await waitFor(() => work()?.querySelectorAll("a").length === 4 && Boolean(button(work(), "Show more")));
    expect(work().querySelector("li")?.textContent).toContain("Approve the plan");
    expect(work().querySelector("a")?.textContent).toContain("Scout");
    const waiting = work().querySelector<HTMLButtonElement>("li button")!;
    expect(waiting.textContent).toContain("Waiting on you");
    await act(async () => waiting.click());
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain("A decision is due.");
    await act(async () => document.querySelector<HTMLButtonElement>('[role="dialog"] [aria-label="Close dialog"]')!.click());
    await act(async () => button(work(), "Show more").click());
    expect(work().querySelectorAll("li")).toHaveLength(8);
    expect(button(work(), "Show more")).toBeUndefined();

    await act(async () => button(host, "Hide").click());
    await act(async () => host.querySelector<HTMLButtonElement>('[aria-label="Close panel"]')!.click());
    expect(pill.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(pill);
    await act(async () => pill.click());
    expect(pill.getAttribute("aria-expanded")).toBe("true");
    expect(button(host, "Create a routine")).toBeUndefined();
    await act(async () => button(host, "Show").click());
    expect(button(host, "Create a routine")).toBeDefined();
    await waitFor(() => Boolean(work().querySelector("a")));
    await act(async () => work().querySelector("a")!.click());
    expect(host.textContent).toContain("Board destination");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    localStorage.removeItem(suggestionKey);
  }
});

test("peer bot setup shows Model and Effort controls without Edit bot or Edit contract", async () => {
  const agents = [
    {
      id: "researcher",
      name: "Researcher",
      description: "Reads sources and summarizes facts.",
      systemPrompt: "Cite sources.",
      emoji: "🔍",
      workspace: "/tmp/researcher.md",
      rules: "Verify before answering.",
      mood: "idle",
    },
  ];

  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/agents") {
      return Response.json({ items: agents });
    }
    if (path.startsWith("/api/team-activity")) {
      return Response.json({ items: [], nextCursor: null });
    }
    if (path.startsWith("/api/agent-loops")) {
      return Response.json({ items: [] });
    }
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path === "/api/mcp/status") return Response.json([]);
    if (path.startsWith("/api/runs") || path.startsWith("/api/background-runs")) {
      return Response.json({ items: [] });
    }
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c1",
        olderCursor: null,
        messages: [],
        state: {
          pendingInputRequests: [],
          latestMetrics: null,
          activeRun: null,
        },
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
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat/researcher"]}>
            <Routes>
              <Route path="/chat" element={<ChatPage />} />
              <Route path="/chat/:agentId" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() =>
      Boolean(host.querySelector('section[aria-label="Setup"]')?.textContent?.includes("Model")),
    );
    const setup = host.querySelector('section[aria-label="Setup"]')!;
    expect(setup.textContent).toContain("Model");
    expect(setup.textContent).toContain("Effort");
    expect(button(host, "Edit bot")).toBeUndefined();
    expect(button(host, "Edit contract")).toBeUndefined();
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("bot direct chat hides command/failure banners and uses compact typing dots while working", async () => {
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/agents") {
      return Response.json({
        items: [
          {
            id: "coding-builder",
            name: "Builder",
            description: "Implements changes.",
            emoji: "🛠️",
            workspace: "/tmp/coding-builder.md",
            mood: "focused",
            activeTask: "Rust lane blocked. STATUS: ERROR: Codex exited 1",
          },
        ],
      });
    }
    if (path.startsWith("/api/team-activity")) {
      return Response.json({
        items: [
          {
            id: "m-fail",
            from_agent: "operator",
            to_agent: "coding-builder",
            content: "Implement the parser change",
            state: "failed",
            created_at: "2026-11-28T11:02:00Z",
            failure_reason: "scripts/delegate.py exited 1 with STATUS: ERROR",
          },
        ],
        nextCursor: null,
      });
    }
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path === "/api/mcp/status") return Response.json([]);
    if (path.startsWith("/api/runs") || path.startsWith("/api/background-runs")) {
      return Response.json({ items: [] });
    }
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c1",
        olderCursor: null,
        messages: [],
        state: {
          pendingInputRequests: [],
          latestMetrics: null,
          activeRun: null,
        },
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
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat/coding-builder"]}>
            <Routes>
              <Route path="/chat/:agentId" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() =>
      Boolean(host.textContent?.includes("Implement the parser change")),
    );
    expect(host.textContent).not.toContain("STATUS: ERROR");
    expect(host.textContent).not.toContain("scripts/delegate.py");
    expect(host.textContent).not.toContain("Failed:");
    expect(
      host.querySelector('[role="status"][aria-label="Builder is working"]'),
    ).not.toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
