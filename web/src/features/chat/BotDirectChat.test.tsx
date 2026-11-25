import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register({ url: "http://127.0.0.1:5193" });
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { ChatPage } = await import("./ChatPage");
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

test("direct bot view shows bot info panel, messages, routines, and assigns work", async () => {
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
    if (path === "/api/spaces") return Response.json([]);
    if (path === "/api/mcp/status") return Response.json([]);
    if (path === "/api/system/capabilities") return Response.json({ localClis: [] });
    if (path === "/api/agents/main") {
      return Response.json({ id: "main", name: "Dino", description: "Primary bot", emoji: "🦕", workspace: "" });
    }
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
          epochId: null,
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
          <MemoryRouter initialEntries={["/chat/coding-architect"]}>
            <Routes>
              <Route path="/chat/:agentId" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    await waitFor(() =>
      Boolean(
        host.textContent?.includes("Trace the failing auth test.") &&
          host.textContent?.includes("Always cite exact file paths.") &&
          host.textContent?.includes("Architecture specs and root-cause traces") &&
          host.textContent?.includes("Never edits files directly"),
      ),
    );

    expect(host.textContent).toContain("Messaged coding-builder");
    expect(host.textContent).toContain("Space: coding");

    const routinesTab = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === "Routines",
    );
    expect(routinesTab).toBeDefined();
    await act(async () => routinesTab!.click());
    await waitFor(() => Boolean(host.textContent?.includes("Daily PR scan")));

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

test("Main chat omits duplicate header pill, Context when Developer mode is off, and redundant quick actions", async () => {
  localStorage.removeItem("rushdino-developer-mode");
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path === "/api/spaces") return Response.json([]);
    if (path === "/api/mcp/status") return Response.json([]);
    if (path === "/api/system/capabilities") return Response.json({ localClis: [] });
    if (path === "/api/agents") return Response.json({ items: [] });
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
          epochId: null,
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

    expect(host.querySelector(".chat-floating-pill")).toBeNull();
    expect(host.textContent).not.toContain("Compact session");
    expect(host.textContent).not.toContain("Browse bots & routines");
    expect(host.textContent).not.toContain("Manage Spaces");
    expect(host.textContent).not.toContain("More ideas");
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

test("peer bot profile panel supports inline edit and delete", async () => {
  const requests: { method: string; path: string; body?: Record<string, unknown> }[] = [];
  const agents = [
    {
      id: "researcher",
      name: "Researcher",
      description: "Reads sources and summarizes facts.",
      systemPrompt: "Cite sources.",
      emoji: "🔍",
      workspace: "/tmp/researcher.md",
      rules: "Verify before answering.",
      owns: "Fact verification",
      antiJobs: "Never edit files",
      oversight: "review",
      mood: "idle",
    },
  ];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    if (path === "/api/agents" && method === "GET") {
      return Response.json({ items: agents });
    }
    if (path === "/api/agents" && method === "POST") {
      const body = init?.body ? JSON.parse(String(init.body)) : {};
      requests.push({ method, path, body });
      agents[0] = {
        ...agents[0],
        description: String(body.description ?? agents[0].description),
      };
      return Response.json(agents[0]);
    }
    if (path === "/api/agents/researcher" && method === "DELETE") {
      requests.push({ method, path });
      agents.length = 0;
      return Response.json({ deleted: true, id: "researcher" });
    }
    if (path.startsWith("/api/team-activity")) {
      return Response.json({ items: [], nextCursor: null });
    }
    if (path.startsWith("/api/agent-loops")) {
      return Response.json({ items: [] });
    }
    if (path === "/api/profiles") return Response.json([{ id: "p1", name: "Default" }]);
    if (path === "/api/config") return Response.json({ agent: {} });
    if (path === "/api/spaces") return Response.json([]);
    if (path === "/api/mcp/status") return Response.json([]);
    if (path === "/api/system/capabilities") return Response.json({ localClis: [] });
    if (path === "/api/agents/main") {
      return Response.json({ id: "main", name: "Dino", description: "Primary bot", emoji: "🦕", workspace: "" });
    }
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
          epochId: null,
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
    await waitFor(() => Boolean(host.textContent?.includes("Edit bot")));
    expect(host.textContent).not.toContain("Open files & settings");

    const editBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === "Edit bot",
    )!;
    await act(async () => editBtn.click());
    await waitFor(() =>
      Boolean(document.querySelector('[role="dialog"] input[name="description"]')),
    );
    const descInput = document.querySelector<HTMLInputElement>(
      '[role="dialog"] input[name="description"]',
    )!;
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(descInput, "Updated researcher role.");
      descInput.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const saveBtn = [...document.querySelectorAll('[role="dialog"] button')].find(
      (btn) => btn.textContent?.trim() === "Save changes",
    )!;
    await act(async () => saveBtn.click());
    await waitFor(() =>
      requests.some((req) => req.method === "POST" && req.path === "/api/agents"),
    );

    const deleteBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === "Delete bot",
    )!;
    await act(async () => deleteBtn.click());
    const confirmBtn = [...host.querySelectorAll("button")].find(
      (btn) => btn.textContent?.trim() === "Confirm delete",
    )!;
    await act(async () => confirmBtn.click());
    await waitFor(() =>
      requests.some(
        (req) => req.method === "DELETE" && req.path === "/api/agents/researcher",
      ),
    );
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
