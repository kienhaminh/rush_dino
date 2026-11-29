import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, beforeEach, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
// The session panel keeps its tabs per session in this browser; each test starts clean.
beforeEach(() => window.localStorage.clear());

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

test("BuildSpacePage enables Build Space and starts a session in the new project folder", async () => {
  const originalFetch = globalThis.fetch;
  let enabled = false;
  let project: { id: string; name: string; path: string } | undefined;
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

    if (url === "/api/spaces/build/repos" && method === "POST") {
      const { path, name = "project" } = JSON.parse(String(init?.body));
      project = { id: "repo-new", name, path };
      return Response.json(project);
    }
    if (url.startsWith("/api/spaces/build/folders") && method === "GET") {
      return Response.json({
        currentPath: "/Users/operator",
        parentPath: "/Users",
        homePath: "/Users/operator",
        canSelectCurrent: false,
        entries: [
          {
            name: "project",
            path: "/tmp/project",
            isGitRepo: true,
            selectable: true,
          },
        ],
      });
    }
    if (url === "/api/spaces/build/repos") {
      return Response.json({ items: project ? [project] : [] });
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
    expect(
      host.querySelector('button[aria-label="New thread"]'),
    ).not.toBeNull();
    // The sidebar keeps one +; with no project the center is the new session screen.
    expect(host.querySelector('button[aria-label="New project"]')).toBeNull();
    const picker = host.querySelector('section[aria-label="New session"]')!;
    expect(picker).not.toBeNull();
    expect(picker.textContent).toContain("No projects yet");
    const chooseFolder = Array.from(
      picker.querySelectorAll<HTMLButtonElement>("button"),
    ).find((btn) => btn.textContent?.includes("Choose a folder to work in"))!;
    expect(chooseFolder).toBeDefined();
    await act(async () => chooseFolder.click());
    await flushUi();
    const dialog = document.querySelector('[role="dialog"]')!;
    expect(dialog).toBeDefined();
    expect(dialog.textContent).toContain("New project");

    const nameInput = dialog.querySelector<HTMLInputElement>(
      'input[name="projectName"]',
    )!;
    await act(async () => {
      setFormValue(nameInput, "My Local Project");
    });
    const selectFolderBtn = dialog.querySelector<HTMLButtonElement>(
      'button[aria-label="Select project"]',
    )!;
    await act(async () => selectFolderBtn.click());
    await act(async () =>
      dialog.querySelector<HTMLButtonElement>('button[type="submit"]')!.click(),
    );
    await flushUi();
    expect(
      JSON.parse(
        calls.find(
          (call) =>
            call.url === "/api/spaces/build/repos" && call.method === "POST",
        )?.body ?? "{}",
      ),
    ).toEqual({ path: "/tmp/project", name: "My Local Project" });

    // With no session yet, the first prompt creates one in the selected project.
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
      repoId: "repo-new",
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

test("BuildSpacePage renames the project and guards IME Enter when sending to Main", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let projectName = "rushdino";
  let starterBootstrapped = false;

  const sampleProject = () => ({
    id: "repo-1",
    name: projectName,
    path: "/tmp/rushdino",
    defaultBranch: "main",
    sourceUrl: "https://github.com/example/rushdino",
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
      projectName = parsed.name;
      return Response.json(sampleProject());
    }

    if (url === "/api/spaces/build/sessions") {
      return new Response(JSON.stringify({ items: [sampleSession()] }), {
        status: 200,
      });
    }

    if (
      url ===
      "/api/spaces/build/sessions/sess-1/diff?path=crates%2Fserver%2Fsrc%2Froutes%2Fauth.rs"
    ) {
      return Response.json({
        path: "crates/server/src/routes/auth.rs",
        patch: "@@ -1,1 +1,1 @@\n-old check\n+token check\n",
        truncated: false,
      });
    }

    if (url === "/api/spaces/build/sessions/sess-1/git") {
      return Response.json({
        changes: {
          state: "ready",
          totalFiles: 2,
          files: [
            { path: "crates/server/src/routes/auth.rs", added: 9, deleted: 3 },
            { path: "assets/logo.png", added: null, deleted: null },
          ],
        },
        pullRequest: {
          state: "found",
          pr: {
            number: 491,
            title: "Refactor auth middleware",
            url: "https://github.com/example/rushdino/pull/491",
            state: "open",
            isDraft: false,
            mergeable: "mergeable",
            mergeState: "clean",
            headBranch: "build/refactor-auth-sess1",
            baseBranch: "main",
            checks: [
              {
                name: "web",
                workflow: "ci",
                result: "passed",
                url: "https://github.com/example/rushdino/runs/1",
                startedAt: "2026-11-26T00:00:00Z",
                completedAt: "2026-11-26T00:01:04Z",
              },
              { name: "server", workflow: "ci", result: "pending" },
            ],
            reviews: [{ author: "tri", state: "approved" }],
          },
        },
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

    if (
      url === "/api/spaces/build/sessions/sess-1/messages" &&
      method === "POST"
    ) {
      return new Response(
        JSON.stringify({
          session: sampleSession(),
          run: { id: "main-run" },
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
            {
              message: {
                id: "chat-2",
                role: "assistant",
                content: "Auth checks are tightened and reviewed.",
                created_at: "2026-11-26T00:05:00Z",
              },
              order: {
                createdAtText: "2026-11-26T00:05:00Z",
                stream: 0,
                position: "1",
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
    // The thread shows outcomes: work items, numbered posts without scope or proof, and the result.
    const thread = host.querySelector('[aria-label="Build conversation"]')!;
    expect(
      thread.querySelector('[aria-label="Work items"]')?.textContent,
    ).toContain("Inspect middleware routes");
    expect(thread.textContent).toContain("0 of 1 done");
    const post = thread.querySelector<HTMLElement>('article[aria-label*="#1"]');
    expect(post?.textContent).toContain(
      "Implement token check in routes/auth.rs",
    );
    expect(thread.textContent).not.toContain("Scope:");
    expect(thread.textContent).not.toContain("Proof:");
    await waitForText(host, "PR #491 · build/refactor-auth-sess1 → main");
    const result = thread.querySelector('[aria-label="Result"]');
    expect(result?.textContent).toContain(
      "Auth checks are tightened and reviewed.",
    );
    expect(result?.textContent).toContain("1/2 checks passed");
    expect(result?.textContent).toContain("Approved");
    expect(
      host.querySelector('button[aria-current="page"]')?.textContent,
    ).toContain("Refactor auth middleware");
    // The inspector shows the branch's pull request, checks, reviews and changes from git.
    expect(host.textContent).toContain("#491 Refactor auth middleware");
    expect(host.textContent).toContain("Ready to merge");
    expect(host.textContent).toContain("1/2 passed");
    expect(host.textContent).toContain("Passed · 1m 04s");
    expect(host.textContent).toContain("Approved");
    expect(host.textContent).toContain("auth.rs+9 −3");
    expect(host.textContent).toContain("binary");
    expect(
      host.querySelector(
        'a[href="https://github.com/example/rushdino/pull/491"]',
      )?.textContent,
    ).toBe("GitHub ↗");
    // The Changes tab counts the branch's changed files.
    const tab = (name: string) =>
      Array.from(host.querySelectorAll<HTMLButtonElement>('[role="tab"]')).find(
        (el) => el.textContent?.startsWith(name),
      );
    expect(
      Array.from(host.querySelectorAll('[role="tab"]')).map(
        (el) => el.textContent,
      ),
    ).toEqual(["Overview", "Changes2", "Files", "Processes"]);
    // A changed file in the Inspector opens the Changes tab on its diff; Overview comes back.
    const openDiff = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Open the diff of crates/server/src/routes/auth.rs"]',
    )!;
    await act(async () => openDiff.click());
    await waitForText(host, "token check");
    expect(
      host.querySelector(
        'table[aria-label="Diff of crates/server/src/routes/auth.rs"]',
      )?.textContent,
    ).toContain("old check");
    expect(tab("Changes")?.getAttribute("aria-selected")).toBe("true");
    expect(
      host.querySelector('ul[aria-label="Changed files"] [aria-current="true"]')
        ?.textContent,
    ).toContain("auth.rs");
    await act(async () => tab("Overview")!.click());
    await waitForText(host, "Ready to merge");
    expect(tab("Overview")?.getAttribute("aria-selected")).toBe("true");
    // Shortcuts: Control+Shift on macOS, Alt+Shift elsewhere, read by the physical key.
    const mac = /Mac|iPhone|iPad/.test(
      navigator.platform || navigator.userAgent,
    );
    const press = (code: string) =>
      act(async () => {
        window.dispatchEvent(
          new KeyboardEvent("keydown", {
            code,
            shiftKey: true,
            ctrlKey: mac,
            altKey: !mac,
            bubbles: true,
            cancelable: true,
          }),
        );
      });
    await press("Digit2");
    expect(tab("Changes")?.getAttribute("aria-selected")).toBe("true");
    await press("BracketLeft");
    expect(tab("Overview")?.getAttribute("aria-selected")).toBe("true");
    await press("Period");
    expect(host.querySelector('aside[aria-label="Session panel"]')).toBeNull();
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>(
          'button[aria-label="Show session panel"]',
        )!
        .click(),
    );
    expect(
      host.querySelector('aside[aria-label="Session panel"]'),
    ).not.toBeNull();

    // Session Tasks shows the task counts by board status.
    const counts = host.querySelector('dl[aria-label="Task counts"]')!;
    const inProgress = Array.from(counts.querySelectorAll("dt")).find(
      (dt) => dt.textContent === "In Progress",
    );
    expect(inProgress?.nextElementSibling?.textContent).toBe("1");

    expect(host.textContent).not.toContain(
      "Main reads your request and splits it across the team.",
    );
    expect(host.querySelector('[data-slot="message-scroller"]')).not.toBeNull();
    expect(host.textContent).toContain("/tmp/rushdino");
    expect(host.textContent).toContain("https://github.com/example/rushdino");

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

    // Explicit Send submits the prompt.
    const sendBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send"]',
    );
    expect(sendBtn).not.toBeNull();
    await act(async () => sendBtn!.click());
    await flushUi();

    const sent = calls.find(
      (call) =>
        call.url === "/api/spaces/build/sessions/sess-1/messages" &&
        call.method === "POST",
    );
    expect(JSON.parse(sent?.body ?? "{}")).toEqual({
      message: "Add unit tests for revoked tokens",
    });

    const nameInput = host.querySelector<HTMLInputElement>(
      "#project-name-input",
    )!;
    await act(async () => setFormValue(nameInput, "RushDino Platform"));
    const saveProjBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.includes("Save project"),
    );
    await act(async () => saveProjBtn!.click());
    await flushUi();
    const renamed = calls.find(
      (call) =>
        call.url === "/api/spaces/build/repos/repo-1" &&
        call.method === "PATCH",
    );
    expect(JSON.parse(renamed?.body ?? "{}")).toEqual({
      name: "RushDino Platform",
    });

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
      host.querySelectorAll<HTMLButtonElement>("button[aria-expanded]"),
    ).find((btn) => btn.textContent?.includes("Two"));
    await act(async () => two!.click());
    await flushUi();

    // Clicking a project folder only expands it without leaving the active session.
    expect(two?.getAttribute("aria-expanded")).toBe("true");
    expect(host.querySelector("h1")?.textContent).toBe("Old work");

    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="New thread"]')!
        .click(),
    );
    await flushUi();

    // Now the old project's session is not shown, and picking Two targets repo-2.
    expect(host.querySelector("h1")?.textContent).toBe("Build Workspace");
    const twoChoice = Array.from(
      host.querySelectorAll<HTMLButtonElement>(
        'ul[aria-label="Recent projects"] button',
      ),
    ).find((btn) => btn.textContent?.includes("Two"));
    await act(async () => twoChoice!.click());
    await flushUi();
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
      initialMessage: "Add a changelog",
    });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage asks for a review of a project a removed session could write, then starts the session", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  let reviewed = false;
  const project = (id: string, name: string, sessionCount: number) => ({
    id,
    name,
    path: `/tmp/${id}`,
    defaultBranch: "main",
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
    if (url === "/api/spaces/build/repos/repo-2/reviewed") {
      reviewed = true;
      return Response.json({ reviewed: true, id: "repo-2" });
    }
    if (url === "/api/spaces/build/sessions" && method === "POST")
      return reviewed
        ? Response.json({ ...session, id: "sess-new", repoId: "repo-2" })
        : Response.json(
            { error: "check the project", code: "project_needs_review" },
            { status: 409 },
          );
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
      host.querySelectorAll<HTMLButtonElement>("button[aria-expanded]"),
    ).find((btn) => btn.textContent?.includes("Two"));
    await act(async () => two!.click());
    await flushUi();

    // Clicking a project folder only expands it without leaving the active session.
    expect(two?.getAttribute("aria-expanded")).toBe("true");
    expect(host.querySelector("h1")?.textContent).toBe("Old work");

    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="New thread"]')!
        .click(),
    );
    await flushUi();

    // Now the old project's session is not shown, and picking Two targets repo-2.
    expect(host.querySelector("h1")?.textContent).toBe("Build Workspace");
    const twoChoice = Array.from(
      host.querySelectorAll<HTMLButtonElement>(
        'ul[aria-label="Recent projects"] button',
      ),
    ).find((btn) => btn.textContent?.includes("Two"));
    await act(async () => twoChoice!.click());
    await flushUi();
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
    expect(host.textContent).toContain("Check Two before its next session");
    expect(host.textContent).toContain(".git/hooks");
    const confirm = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("I checked it"),
    );
    await act(async () => confirm!.click());
    await flushUi();
    await flushUi();
    const posts = calls.filter(
      (call) =>
        call.url === "/api/spaces/build/sessions" && call.method === "POST",
    );
    expect(posts).toHaveLength(2);
    expect(JSON.parse(posts[1].body ?? "{}")).toMatchObject({
      repoId: "repo-2",
      initialMessage: "Add a changelog",
    });
    expect(
      calls.some(
        (call) =>
          call.url === "/api/spaces/build/repos/repo-2/reviewed" &&
          call.method === "POST",
      ),
    ).toBe(true);
    expect(host.textContent).not.toContain("before its next session");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage sidebar: tree, pins, search and a new thread in the open project", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  const project = (id: string, name: string, pinnedAt?: string) => ({
    id,
    name,
    path: `/tmp/${id}`,
    defaultBranch: "main",
    sessionCount: 1,
    pinnedAt,
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  });
  const session = (
    id: string,
    title: string,
    repoId: string | null,
    status: string,
  ) => ({
    id,
    title,
    repoId,
    repoPath: `/tmp/${repoId ?? "gone"}`,
    baseBranch: "main",
    branchName: null,
    conversationId: `build-${id}`,
    missionId: `mission-${id}`,
    status,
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
  });
  const sessions = [
    session("sess-1", "Old work", "repo-1", "building"),
    session("sess-2", "Docs pass", "repo-2", "intake"),
    session("sess-3", "Orphan fix", null, "done"),
  ];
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
        items: [
          project("repo-1", "One", "2026-11-27T00:00:00Z"),
          project("repo-2", "Two"),
        ],
      });
    if (url === "/api/spaces/build/sessions" && method === "GET")
      return Response.json({ items: sessions });
    if (url === "/api/spaces/build/sessions" && method === "POST")
      return Response.json({ ...sessions[0], id: "sess-new" });
    if (url.endsWith("/pin") && method === "PUT")
      return Response.json({ ...sessions[0], pinnedAt: "2026-11-28" });
    if (url === "/api/spaces/build/sessions/sess-1")
      return Response.json({
        session: sessions[0],
        tasks: [],
        teamMessages: [],
      });
    if (url === "/api/agents") return Response.json({ items: [] });
    if (url.startsWith("/api/conversations/")) {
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
  const folder = (name: string) =>
    Array.from(
      host.querySelectorAll<HTMLButtonElement>(
        'section[aria-label="Projects"] button[aria-expanded]',
      ),
    ).find((btn) => btn.textContent === name);
  const treeText = () =>
    host.querySelector('section[aria-label="Projects"]')?.textContent ?? "";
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
            <LocationProbe />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await waitForText(host, "Old work");

    // Only the open project is expanded; a removed project's sessions sit under No project.
    expect(folder("One")?.getAttribute("aria-expanded")).toBe("true");
    expect(folder("Two")?.getAttribute("aria-expanded")).toBe("false");
    expect(folder("No project")?.getAttribute("aria-expanded")).toBe("false");
    expect(treeText()).toContain("Old work");
    expect(treeText()).not.toContain("Docs pass");

    // Clicking a collapsed project expands it in place without changing the open session or URL.
    await act(async () => folder("Two")!.click());
    expect(folder("Two")?.getAttribute("aria-expanded")).toBe("true");
    expect(folder("One")?.getAttribute("aria-expanded")).toBe("true");
    expect(treeText()).toContain("Docs pass");
    expect(host.querySelector('[data-testid="location"]')?.textContent).toBe(
      "/spaces/build/sess-1",
    );
    await act(async () => folder("Two")!.click());
    expect(folder("Two")?.getAttribute("aria-expanded")).toBe("false");
    expect(treeText()).not.toContain("Docs pass");
    expect(
      host.querySelector('section[aria-label="Pinned"]')?.textContent,
    ).toContain("One");
    expect(
      host.querySelector('button[aria-current="page"]')?.textContent,
    ).toContain("Old work, Building");

    // The top row counts the sessions waiting on the operator and those running.
    expect(
      host.querySelector('[aria-label="Session counts"]')?.textContent,
    ).toBe("0 Need You1 Running");
    // Search reaches collapsed projects.
    const searchBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Search"]',
    )!;
    await act(async () => searchBtn.click());
    const search = host.querySelector<HTMLInputElement>(
      'input[aria-label="Search projects and threads"]',
    )!;
    await act(async () => setFormValue(search, "docs"));
    expect(treeText()).toContain("Docs pass");
    expect(treeText()).not.toContain("Old work");
    await act(async () => setFormValue(search, ""));

    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Pin Old work"]')!
        .click(),
    );
    await flushUi();
    const pin = calls.find((call) => call.method === "PUT");
    expect(pin?.url).toBe("/api/spaces/build/sessions/sess-1/pin");
    expect(JSON.parse(pin?.body ?? "{}")).toEqual({ pinned: true });

    // The sidebar has one +: New thread, which opens the new session screen.
    const pluses = Array.from(
      host.querySelectorAll('nav[aria-label="Threads"] button'),
    ).filter((btn) => btn.querySelector("svg.lucide-plus"));
    expect(pluses.map((btn) => btn.getAttribute("aria-label"))).toEqual([
      "New thread",
    ]);
    const newThread = host.querySelector<HTMLButtonElement>(
      'button[aria-label="New thread"]',
    )!;
    await act(async () => newThread.click());
    await flushUi();
    expect(host.querySelector('[data-testid="location"]')?.textContent).toBe(
      "/spaces/build",
    );
    expect(host.querySelector("h1")?.textContent).toBe("Build Workspace");
    expect(folder("One")?.getAttribute("aria-expanded")).toBe("true");
    const picker = host.querySelector('section[aria-label="New session"]')!;
    // The session panel belongs to an open session; the new session screen has none.
    expect(host.querySelector('aside[aria-label="Session panel"]')).toBeNull();
    expect(
      host.querySelector('button[aria-label="Show session panel"]'),
    ).toBeNull();
    const rows = () =>
      Array.from(
        picker.querySelectorAll<HTMLButtonElement>(
          'ul[aria-label="Recent projects"] button',
        ),
      );
    // Most recently updated first; the open project is the picked one.
    expect(rows().map((row) => row.textContent)).toEqual(["One", "Two"]);
    expect(rows()[0].getAttribute("aria-pressed")).toBe("true");
    // Picking a project keeps the new session screen instead of opening its sessions.
    await act(async () => rows()[1].click());
    await flushUi();
    expect(host.querySelector('[data-testid="location"]')?.textContent).toBe(
      "/spaces/build",
    );
    expect(rows()[1].getAttribute("aria-pressed")).toBe("true");
    expect(
      host.querySelector('button[aria-label="Project: Two"]'),
    ).not.toBeNull();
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
      initialMessage: "Add a changelog",
    });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("BuildSpacePage sidebar: Latest lists every session newest first, with Pinned and Search", async () => {
  const originalFetch = globalThis.fetch;
  const project = (id: string, name: string, pinnedAt?: string) => ({
    id,
    name,
    path: `/tmp/${id}`,
    defaultBranch: "main",
    sessionCount: 1,
    pinnedAt,
    createdAt: "2026-11-26T00:00:00Z",
    updatedAt: "2026-11-26T00:00:00Z",
  });
  const session = (
    id: string,
    title: string,
    repoId: string,
    status: string,
    updatedAt: string,
  ) => ({
    id,
    title,
    repoId,
    repoPath: `/tmp/${repoId}`,
    baseBranch: "main",
    branchName: null,
    conversationId: `build-${id}`,
    missionId: `mission-${id}`,
    status,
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
    updatedAt,
  });
  const sessions = [
    session("sess-1", "Old work", "repo-1", "building", "2026-11-26T01:00:00Z"),
    session("sess-2", "Docs pass", "repo-2", "done", "2026-11-28T01:00:00Z"),
    session("sess-3", "Mid fix", "repo-1", "done", "2026-11-27T01:00:00Z"),
  ];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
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
        items: [
          project("repo-1", "One", "2026-11-27T00:00:00Z"),
          project("repo-2", "Two"),
        ],
      });
    if (url === "/api/spaces/build/sessions")
      return Response.json({ items: sessions });
    if (url === "/api/spaces/build/sessions/sess-1")
      return Response.json({
        session: sessions[0],
        tasks: [],
        teamMessages: [],
      });
    if (url === "/api/agents") return Response.json({ items: [] });
    if (url.startsWith("/api/conversations/")) {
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
  // The View menu (filter icon) picks Projects or Latest.
  const chooseView = async (name: string) => {
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="View"]')!
        .click(),
    );
    await flushUi();
    const item = Array.from(
      document.querySelectorAll<HTMLElement>('[role="menuitem"]'),
    ).find((el) => el.textContent?.trim() === name)!;
    await act(async () => item.click());
    await flushUi();
  };
  const latestRows = () =>
    Array.from(host.querySelectorAll('ul[aria-label="Latest sessions"] li'));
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
    await waitForText(host, "Old work");

    // The tree is the default mode.
    expect(host.querySelector('section[aria-label="Projects"]')).not.toBeNull();
    expect(latestRows()).toHaveLength(0);

    await chooseView("Latest");
    expect(host.querySelector('section[aria-label="Projects"]')).toBeNull();
    expect(host.textContent).toContain("Latest Sessions");
    // Newest first across projects, each with its project name.
    expect(latestRows().map((row) => row.textContent)).toEqual([
      expect.stringContaining("Docs pass"),
      expect.stringContaining("Mid fix"),
      expect.stringContaining("Old work"),
    ]);
    expect(latestRows()[0].textContent).toContain("Two");
    expect(latestRows()[2].textContent).toContain("One");
    expect(
      host.querySelector('section[aria-label="Pinned"]')?.textContent,
    ).toContain("One");

    // Search in Latest keeps sessions whose title or project name matches.
    const searchBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Search"]',
    )!;
    await act(async () => searchBtn.click());
    const search = host.querySelector<HTMLInputElement>(
      'input[aria-label="Search projects and threads"]',
    )!;
    await act(async () => setFormValue(search, "two"));
    expect(latestRows().map((row) => row.textContent)).toEqual([
      expect.stringContaining("Docs pass"),
    ]);
    await act(async () => setFormValue(search, "fix"));
    expect(latestRows().map((row) => row.textContent)).toEqual([
      expect.stringContaining("Mid fix"),
    ]);
    await act(async () => setFormValue(search, ""));

    await chooseView("Projects");
    expect(host.querySelector('section[aria-label="Projects"]')).not.toBeNull();
    expect(latestRows()).toHaveLength(0);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
