import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { BuildSpacePage } = await import("./BuildSpacePage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function flushUi() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

function setFormValue(
  el: HTMLInputElement | HTMLTextAreaElement,
  value: string,
) {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")!.set!;
  setter.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

test("BuildSpacePage guards disabled Build Space and lets operator toggle on", async () => {
  const originalFetch = globalThis.fetch;
  let enabled = false;
  const calls: { url: string; method: string }[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method });

    if (url === "/api/spaces" && method === "GET") {
      return new Response(
        JSON.stringify([
          {
            id: "build",
            version: "0.2.0",
            description: "Build Space",
            installed: true,
            enabled,
            screens: [
              {
                id: "build-home",
                label: "Build",
                route: "/spaces/build",
                icon: "hammer",
              },
            ],
            error: null,
          },
        ]),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/toggle" && method === "POST") {
      enabled = true;
      return new Response(
        JSON.stringify({
          id: "build",
          version: "0.2.0",
          description: "Build Space",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        }),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/repos") {
      return new Response(JSON.stringify({ items: [] }), { status: 200 });
    }
    if (url === "/api/spaces/build/sessions") {
      return new Response(JSON.stringify({ items: [] }), { status: 200 });
    }
    if (url === "/api/agents") {
      return new Response(JSON.stringify({ items: [] }), { status: 200 });
    }

    return new Response(JSON.stringify({}), { status: 200 });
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
          <MemoryRouter initialEntries={["/spaces/build"]}>
            <Routes>
              <Route path="/spaces/build" element={<BuildSpacePage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await flushUi();

    expect(host.textContent).toContain("Build Space is turned off");

    const enableBtn = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("Enable Build Space"),
    );
    expect(enableBtn).toBeDefined();

    await act(async () => enableBtn!.click());
    await flushUi();

    expect(host.textContent).toContain("Build Sessions");
    expect(host.textContent).toContain("Start a Build Session");
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/toggle" && call.method === "POST",
      ),
    ).toBe(true);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage loads session, toggles mode, sends prompt, and bootstraps starter team", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let sessionMode: "auto_run" | "confirm_plan" = "auto_run";
  let starterBootstrapped = false;

  const sampleSession = () => ({
    id: "sess-1",
    title: "Refactor auth middleware",
    repoId: "repo-1",
    repoPath: "/tmp/rushdino",
    baseBranch: "main",
    branchName: "build/refactor-auth-sess1",
    conversationId: "build-sess-1",
    missionId: "mission-sess-1",
    mode: sessionMode,
    status: "analyzing",
    summary: "",
    taskCounts: {
      total: 1,
      backlog: 0,
      inProgress: 1,
      review: 0,
      blocked: 0,
      done: 0,
    },
    activeRunId: null,
    activeRunState: null,
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  });

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });

    if (url === "/api/spaces") {
      return new Response(
        JSON.stringify([
          {
            id: "build",
            version: "0.2.0",
            description: "Build Space",
            installed: true,
            enabled: true,
            screens: [
              {
                id: "build-home",
                label: "Build",
                route: "/spaces/build",
                icon: "hammer",
              },
            ],
            error: null,
          },
        ]),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/repos") {
      return new Response(
        JSON.stringify({
          items: [
            {
              id: "repo-1",
              name: "rushdino",
              path: "/tmp/rushdino",
              defaultBranch: "main",
              description: "Main repo",
              createdAt: "2026-11-26T00:00:00Z",
              updatedAt: "2026-11-26T00:00:00Z",
            },
          ],
        }),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/sessions") {
      return new Response(JSON.stringify({ items: [sampleSession()] }), {
        status: 200,
      });
    }

    if (url === "/api/spaces/build/sessions/sess-1" && method === "GET") {
      return new Response(
        JSON.stringify({
          session: sampleSession(),
          tasks: [
            {
              id: "task-1",
              title: "Inspect middleware routes",
              description: "Check caller tokens",
              status: "in_progress",
              priority: "high",
              assignedAgent: "build-architect",
              position: 0,
              labels: ["build:sess-1"],
              createdBy: "main",
              createdAt: "2026-11-26T00:00:00Z",
              updatedAt: "2026-11-26T00:00:00Z",
            },
          ],
          teamMessages: [
            {
              id: "msg-1",
              from_agent: "build-architect",
              to_agent: "build-engineer",
              content: "Implement token check in routes/auth.rs",
              created_at: "2026-11-26T00:01:00Z",
              state: "unread",
              kind: "delegate",
              expected_proof: "cargo test -p rushdino-server auth",
              boundaries: "crates/server/src/routes/auth.rs",
            },
          ],
        }),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/sessions/sess-1" && method === "PATCH") {
      const parsed = JSON.parse(body ?? "{}");
      if (parsed.mode) {
        sessionMode = parsed.mode;
      }
      return new Response(JSON.stringify(sampleSession()), { status: 200 });
    }

    if (
      url === "/api/spaces/build/sessions/sess-1/messages" &&
      method === "POST"
    ) {
      return new Response(
        JSON.stringify({
          session: sampleSession(),
          run: {
            id: "run-1",
            conversationId: "build-sess-1",
            state: "running",
          },
        }),
        { status: 200 },
      );
    }

    if (url === "/api/conversations/build-sess-1/updates") {
      return new Response(
        JSON.stringify({
          kind: "snapshot",
          cursor: "1",
          messages: [
            {
              message: {
                id: "chat-1",
                role: "user",
                content: "Please tighten auth checks",
                created_at: "2026-11-26T00:00:10Z",
              },
              order: {
                createdAtText: "2026-11-26T00:00:10Z",
                stream: 0,
                position: "0",
              },
            },
          ],
          olderCursor: null,
          state: {
            activeRun: null,
            pendingInputRequests: [],
          },
        }),
        { status: 200 },
      );
    }

    if (url === "/api/agents") {
      const items = starterBootstrapped
        ? [
            { id: "build-architect", name: "Architect", description: "", emoji: "🦕", workspace: "/tmp" },
            { id: "build-engineer", name: "Engineer", description: "", emoji: "🦖", workspace: "/tmp" },
            { id: "build-reviewer", name: "Reviewer", description: "", emoji: "🦖", workspace: "/tmp" },
          ]
        : [];
      return new Response(JSON.stringify({ items }), { status: 200 });
    }

    if (url === "/api/spaces/build/bootstrap-team" && method === "POST") {
      starterBootstrapped = true;
      return new Response(
        JSON.stringify({
          created: ["build-architect", "build-engineer", "build-reviewer"],
          existing: [],
        }),
        { status: 200 },
      );
    }

    return new Response(JSON.stringify({}), { status: 200 });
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
          <MemoryRouter initialEntries={["/spaces/build/sess-1"]}>
            <Routes>
              <Route path="/spaces/build/:sessionId" element={<BuildSpacePage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await flushUi();

    expect(host.textContent).toContain("Refactor auth middleware");
    expect(host.textContent).toContain("build/refactor-auth-sess1");
    expect(host.textContent).toContain("Inspect middleware routes");
    expect(host.textContent).toContain("Implement token check in routes/auth.rs");

    const reviewBtn = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("Review plan first"),
    );
    expect(reviewBtn).toBeDefined();
    await act(async () => reviewBtn!.click());
    await flushUi();

    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/sessions/sess-1" &&
          call.method === "PATCH" &&
          call.body?.includes("confirm_plan"),
      ),
    ).toBe(true);

    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Build prompt"]',
    )!;
    await act(async () => {
      setFormValue(textarea, "Add unit tests for revoked tokens");
    });

    const sendBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.trim() === "Send",
    );
    expect(sendBtn).toBeDefined();
    await act(async () => sendBtn!.click());
    await flushUi();

    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/sessions/sess-1/messages" &&
          call.method === "POST" &&
          call.body?.includes("Add unit tests for revoked tokens"),
      ),
    ).toBe(true);

    const bootstrapBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Create starter Build team"),
    );
    expect(bootstrapBtn).toBeDefined();
    await act(async () => bootstrapBtn!.click());
    await flushUi();

    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/bootstrap-team" &&
          call.method === "POST",
      ),
    ).toBe(true);
    expect(host.textContent).toContain("Architect");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
