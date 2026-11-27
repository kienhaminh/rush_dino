import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes, useLocation } =
  await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { BuildSpacePage } = await import("./BuildSpacePage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

function LocationProbe() {
  return <p data-testid="location">{useLocation().pathname}</p>;
}

async function flushUi() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

/** Flushes until `text` renders; dependent queries (sessions, detail, thread) load in turn. */
async function waitForText(host: HTMLElement, text: string) {
  for (let i = 0; i < 40 && !host.textContent?.includes(text); i++) {
    await flushUi();
  }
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
  const calls: { url: string; method: string; body?: string }[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({
      url,
      method,
      body: typeof init?.body === "string" ? init.body : undefined,
    });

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
    if (url === "/api/spaces/build/sessions" && method === "POST") {
      return Response.json({ id: "sess-new", title: "Add a health check" });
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
              <Route
                path="/spaces/build/:sessionId"
                element={<LocationProbe />}
              />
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

    expect(host.textContent).toContain("Projects");
    expect(host.textContent).toContain("Build Sessions");
    expect(host.textContent).toContain("Start a Build Session");

    // With no session yet, the first prompt creates one that carries it.
    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Build prompt"]',
    )!;
    await act(async () => {
      setFormValue(textarea, "Add a health check\nwith a test");
    });
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Send"]')!
        .click(),
    );
    await flushUi();
    const created = calls.find(
      (call) =>
        call.url === "/api/spaces/build/sessions" && call.method === "POST",
    );
    expect(JSON.parse(created?.body ?? "{}")).toMatchObject({
      title: "Add a health check",
      mode: "auto_run",
      initialMessage: "Add a health check\nwith a test",
    });
    expect(host.querySelector('[data-testid="location"]')?.textContent).toBe(
      "/spaces/build/sess-new",
    );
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

test("BuildSpacePage loads project, edits assignments, switches to assigned_bots, and guards IME Enter", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let sessionMode: "auto_run" | "confirm_plan" = "auto_run";
  let sessionDispatchMode: "main_coordinator" | "assigned_bots" =
    "main_coordinator";
  let projectInstructions = "Always verify SQLite migrations.";
  let projectAssignments = [
    {
      id: "asg-1",
      repoId: "repo-1",
      agentId: "build-architect",
      roleLabel: "Architect",
      responsibilities: "Inspect module boundaries",
      fileScope: "crates/server/**",
      autoRead: true,
      priority: 0,
      createdAt: "2026-11-26T00:00:00Z",
      updatedAt: "2026-11-26T00:00:00Z",
    },
  ];
  let starterBootstrapped = false;

  const sampleProject = () => ({
    id: "repo-1",
    name: "rushdino",
    path: "/tmp/rushdino",
    defaultBranch: "main",
    description: "Main repo",
    instructions: projectInstructions,
    defaultDispatchMode: sessionDispatchMode,
    defaultExecutionMode: sessionMode,
    assignments: projectAssignments,
    sessionCount: 1,
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  });

  const sampleSession = () => ({
    id: "sess-1",
    title: "Refactor auth middleware",
    repoId: "repo-1",
    projectName: "rushdino",
    repoPath: "/tmp/rushdino",
    baseBranch: "main",
    branchName: "build/refactor-auth-sess1",
    conversationId: "build-sess-1",
    missionId: "mission-sess-1",
    mode: sessionMode,
    dispatchMode: sessionDispatchMode,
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
            version: "0.3.0",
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

    if (url === "/api/spaces/build/repos" && method === "GET") {
      return new Response(
        JSON.stringify({
          items: [sampleProject()],
        }),
        { status: 200 },
      );
    }

    if (url === "/api/spaces/build/repos/repo-1" && method === "PATCH") {
      const parsed = JSON.parse(body ?? "{}");
      if (parsed.instructions !== undefined) {
        projectInstructions = parsed.instructions;
      }
      return new Response(JSON.stringify(sampleProject()), { status: 200 });
    }

    if (
      url === "/api/spaces/build/repos/repo-1/assignments" &&
      method === "PUT"
    ) {
      const parsed = JSON.parse(body ?? "{}");
      projectAssignments = (parsed.assignments ?? []).map(
        (item: Record<string, unknown>, idx: number) => ({
          id: `asg-${idx + 1}`,
          repoId: "repo-1",
          agentId: item.agentId,
          roleLabel: item.roleLabel ?? "",
          responsibilities: item.responsibilities ?? "",
          fileScope: item.fileScope ?? "",
          autoRead: Boolean(item.autoRead ?? true),
          priority: idx,
          createdAt: "2026-11-26T00:00:00Z",
          updatedAt: "2026-11-26T00:00:00Z",
        }),
      );
      return new Response(
        JSON.stringify({ repoId: "repo-1", items: projectAssignments }),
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
          project: sampleProject(),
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
              state: "pending",
              kind: "request",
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
      if (parsed.dispatchMode) {
        sessionDispatchMode = parsed.dispatchMode;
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
          run: null,
          dispatched: [
            {
              agentId: "build-architect",
              roleLabel: "Architect",
              messageId: "msg-out-1",
              taskId: "task-out-1",
            },
          ],
          effectiveDispatchMode: "assigned_bots",
          fallbackReason: null,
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
            {
              id: "build-architect",
              name: "Architect",
              description: "",
              emoji: "🦕",
              workspace: "/tmp",
            },
            {
              id: "build-engineer",
              name: "Engineer",
              description: "",
              emoji: "🦖",
              workspace: "/tmp",
            },
            {
              id: "build-reviewer",
              name: "Reviewer",
              description: "",
              emoji: "🦖",
              workspace: "/tmp",
            },
          ]
        : [
            {
              id: "build-architect",
              name: "Architect",
              description: "",
              emoji: "🦕",
              workspace: "/tmp",
            },
          ];
      return new Response(JSON.stringify({ items }), { status: 200 });
    }

    if (url === "/api/spaces/build/bootstrap-team" && method === "POST") {
      starterBootstrapped = true;
      return new Response(
        JSON.stringify({
          created: ["build-engineer", "build-reviewer"],
          existing: ["build-architect"],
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
              <Route
                path="/spaces/build/:sessionId"
                element={<BuildSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await flushUi();
    await waitForText(host, "Please tighten auth checks");

    expect(host.textContent).toContain("Refactor auth middleware");
    expect(host.textContent).toContain("build/refactor-auth-sess1");
    expect(host.textContent).toContain("Inspect middleware routes");
    expect(host.textContent).toContain(
      "Implement token check in routes/auth.rs",
    );
    expect(host.textContent).toContain("Please tighten auth checks");
    expect(host.textContent).toContain(
      "Scope: crates/server/src/routes/auth.rs",
    );
    expect(
      host.querySelector('button[aria-current="page"]')?.textContent,
    ).toContain("Refactor auth middleware");
    // Session Tasks shows the task counts by board status.
    const counts = host.querySelector('dl[aria-label="Task counts"]')!;
    const inProgress = Array.from(counts.querySelectorAll("dt")).find(
      (dt) => dt.textContent === "In Progress",
    );
    expect(inProgress?.nextElementSibling?.textContent).toBe("1");

    // Switch session dispatch mode to assigned_bots
    const assignedBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Assigned bots auto-read"),
    );
    expect(assignedBtn).toBeDefined();
    await act(async () => assignedBtn!.click());
    await flushUi();
    expect(host.textContent).toContain(
      "Direct auto-read (1): Architect (@build-architect)",
    );

    // Switch execution mode to confirm_plan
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

    // IME composition Enter must not submit
    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Build prompt"]',
    )!;
    await act(async () => {
      setFormValue(textarea, "Add unit tests for revoked tokens");
    });
    await act(async () => {
      const imeEvent = new KeyboardEvent("keydown", {
        key: "Enter",
        bubbles: true,
        cancelable: true,
      });
      Object.defineProperty(imeEvent, "isComposing", { value: true });
      textarea.dispatchEvent(imeEvent);
    });
    // Safari commits a composition with an Enter whose keyCode is 229.
    await act(async () => {
      const commit = new KeyboardEvent("keydown", {
        key: "Enter",
        bubbles: true,
        cancelable: true,
      });
      Object.defineProperty(commit, "keyCode", { value: 229 });
      textarea.dispatchEvent(commit);
    });
    await flushUi();
    expect(
      calls.some(
        (call) => call.url === "/api/spaces/build/sessions/sess-1/messages",
      ),
    ).toBe(false);

    // Explicit Send dispatches to assigned bots and renders status notice
    const sendBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send"]',
    );
    expect(sendBtn).not.toBeNull();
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
    expect(host.textContent).toContain(
      "Dispatched directly to 1 project bot(s): Architect.",
    );

    // Save project instructions
    const instrInput = host.querySelector<HTMLTextAreaElement>(
      "#project-instructions-input",
    )!;
    await act(async () => {
      setFormValue(instrInput, "Run cargo test after migrations.");
    });
    const saveProjBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Save project"),
    );
    await act(async () => saveProjBtn!.click());
    await flushUi();
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/repos/repo-1" &&
          call.method === "PATCH" &&
          call.body?.includes("Run cargo test after migrations."),
      ),
    ).toBe(true);

    // Bootstrap starter team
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
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage steers the active run instead of starting a new one", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  const session = {
    id: "sess-2",
    title: "Speed up CI",
    repoId: null,
    repoPath: "/tmp/rushdino",
    baseBranch: "main",
    branchName: null,
    conversationId: "build-sess-2",
    missionId: "mission-sess-2",
    mode: "auto_run",
    status: "building",
    summary: "",
    taskCounts: {
      total: 0,
      backlog: 0,
      inProgress: 0,
      review: 0,
      blocked: 0,
      done: 0,
    },
    activeRunId: "run-9",
    activeRunState: "running",
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  };
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });
    if (url === "/api/spaces") {
      return Response.json([
        {
          id: "build",
          description: "Build Space",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        },
      ]);
    }
    if (url === "/api/spaces/build/repos") return Response.json({ items: [] });
    if (url === "/api/spaces/build/sessions")
      return Response.json({ items: [session] });
    if (url === "/api/spaces/build/sessions/sess-2" && method === "GET") {
      return Response.json({ session, tasks: [], teamMessages: [] });
    }
    if (url === "/api/agents") return Response.json({ items: [] });
    if (url === "/api/conversations/build-sess-2/updates") {
      return Response.json({
        kind: "snapshot",
        cursor: "1",
        messages: [],
        olderCursor: null,
        state: {
          activeRun: { id: "run-9", state: "running" },
          pendingInputRequests: [],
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
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/spaces/build/sess-2"]}>
            <Routes>
              <Route
                path="/spaces/build/:sessionId"
                element={<BuildSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await flushUi();

    expect(host.textContent).toContain("Building");
    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Build prompt"]',
    )!;
    expect(textarea.placeholder).toContain("Steer");
    expect(host.textContent).toContain("Build team is working on Speed up CI");
    await act(async () => {
      setFormValue(textarea, "Skip the flaky e2e job");
    });
    const steerBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Steer"]',
    );
    expect(steerBtn).not.toBeNull();
    await act(async () => steerBtn!.click());
    await flushUi();

    const sent = calls.find(
      (call) =>
        call.url === "/api/spaces/build/sessions/sess-2/messages" &&
        call.method === "POST",
    );
    expect(JSON.parse(sent?.body ?? "{}").steering).toEqual({ runId: "run-9" });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage starts the next prompt in a selected project that has no sessions", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  const project = (id: string, name: string, sessionCount: number) => ({
    id,
    name,
    path: `/tmp/${id}`,
    defaultBranch: "main",
    description: "",
    instructions: "",
    defaultDispatchMode: id === "repo-2" ? "assigned_bots" : "main_coordinator",
    defaultExecutionMode: id === "repo-2" ? "confirm_plan" : "auto_run",
    assignments: [],
    sessionCount,
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  });
  const session = {
    id: "sess-1",
    title: "Old work",
    repoId: "repo-1",
    repoPath: "/tmp/repo-1",
    baseBranch: "main",
    branchName: null,
    conversationId: "build-sess-1",
    missionId: "mission-sess-1",
    mode: "auto_run",
    dispatchMode: "main_coordinator",
    status: "done",
    summary: "",
    taskCounts: {
      total: 0,
      backlog: 0,
      inProgress: 0,
      review: 0,
      blocked: 0,
      done: 0,
    },
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  };
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });
    if (url === "/api/spaces") {
      return Response.json([
        {
          id: "build",
          description: "Build Space",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        },
      ]);
    }
    if (url === "/api/spaces/build/repos")
      return Response.json({
        items: [project("repo-1", "One", 1), project("repo-2", "Two", 0)],
      });
    if (url === "/api/spaces/build/sessions" && method === "GET")
      return Response.json({ items: [session] });
    if (url === "/api/spaces/build/sessions" && method === "POST")
      return Response.json({ ...session, id: "sess-new", repoId: "repo-2" });
    if (url === "/api/spaces/build/sessions/sess-1")
      return Response.json({ session, tasks: [], teamMessages: [] });
    if (url === "/api/agents") return Response.json({ items: [] });
    if (url === "/api/conversations/build-sess-1/updates") {
      return Response.json({
        kind: "snapshot",
        cursor: "1",
        messages: [],
        olderCursor: null,
        state: { activeRun: null, pendingInputRequests: [] },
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
          <MemoryRouter initialEntries={["/spaces/build/sess-1"]}>
            <Routes>
              <Route path="/spaces/build" element={<BuildSpacePage />} />
              <Route
                path="/spaces/build/:sessionId"
                element={<BuildSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await flushUi();
    expect(host.querySelector("h1")?.textContent).toBe("Old work");

    const two = Array.from(
      host.querySelectorAll<HTMLButtonElement>("button[aria-pressed]"),
    ).find((btn) => btn.textContent?.includes("Two"));
    await act(async () => two!.click());
    await flushUi();

    // The old project's session is not shown, so the prompt cannot land in it.
    expect(host.querySelector("h1")?.textContent).toBe("Build Workspace");
    expect(host.textContent).toContain(
      "No auto-read bots assigned to Two — prompts fall back to Main coordinator.",
    );
    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Build prompt"]',
    )!;
    await act(async () => setFormValue(textarea, "Add a changelog"));
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Send"]')!
        .click(),
    );
    await flushUi();
    const created = calls.find(
      (call) =>
        call.url === "/api/spaces/build/sessions" && call.method === "POST",
    );
    expect(JSON.parse(created?.body ?? "{}")).toMatchObject({
      repoId: "repo-2",
      mode: "confirm_plan",
      dispatchMode: "assigned_bots",
      initialMessage: "Add a changelog",
    });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
