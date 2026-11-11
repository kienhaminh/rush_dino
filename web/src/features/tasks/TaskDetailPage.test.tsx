import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register({ url: "http://localhost:3000/" });
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { TaskDetailPage } = await import("./TaskDetailPage");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const node = (id: string) => ({
  id,
  capability: "script",
  instructions: `Run ${id}`,
  dependsOn: [],
  inputs: [],
  outputs: [],
  timeoutSeconds: 60,
  maxAttempts: 1,
  covers: [],
});
const graph = (...ids: string[]) => ({
  schemaVersion: 4,
  objective: "Ship it",
  criteria: ["Done"],
  maxConcurrency: 1,
  nodes: ids.map(node),
  edges: [],
});
const attempt = (nodeId: string, status: string, error: string | null) => ({
  attemptId: `a-${nodeId}`,
  revisionId: "r1",
  nodeId,
  ordinal: 1,
  status,
  input: null,
  output: null,
  error,
  outputDigest: null,
  startedAt: "2026-01-01T00:00:00Z",
  completedAt: "2026-01-01T00:00:52Z",
  traceId: "t",
});
const process = (id: string, mode: "fixed" | "adaptive", name: string) => ({
  id,
  version: 3,
  name,
  purpose: `${name} purpose`,
  instructions: "",
  completionCriteria: ["Done"],
  mode,
  reviewState: mode === "fixed" ? "approved" : "task_local",
  enabled: true,
  maxNodes: 6,
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:00:00Z",
});
const task = {
  id: "task_1",
  version: 4,
  title: "Release notes people actually read",
  request: "Write release notes for 0.9.2.",
  criteria: ["Every breaking change has a migration step"],
  projectId: "p1",
  preferredProcessId: null,
  workflowSelection: "auto",
  state: "running",
  reason: null,
  result: null,
  currentProcessName: "Discovery",
  currentProcessId: null,
  phaseCount: 2,
  startedAt: "2026-01-01T00:00:00Z",
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:05:00Z",
  preparation: null,
  phases: [
    {
      id: "ph1",
      ordinal: 0,
      process: process("release", "fixed", "Docs update"),
      workflowId: "wf1",
      batches: [
        {
          ordinal: 1,
          workflowId: "wf1",
          state: "completed",
          graph: graph("collect_prs"),
          attempts: [attempt("collect_prs", "succeeded", null)],
        },
      ],
      state: "completed",
      summary: null,
      createdAt: "2026-01-01T00:00:00Z",
      updatedAt: "2026-01-01T00:02:00Z",
    },
    {
      id: "ph2",
      ordinal: 1,
      process: process("adaptive_ph2", "adaptive", "Discovery"),
      workflowId: "wf2",
      batches: [
        {
          ordinal: 1,
          workflowId: "wf2",
          state: "failed",
          reason: "node_failed",
          graph: graph("draft"),
          attempts: [
            attempt("draft", "failed", "HTTP 503 Service Unavailable"),
          ],
        },
      ],
      state: "running",
      summary: null,
      createdAt: "2026-01-01T00:02:00Z",
      updatedAt: "2026-01-01T00:05:00Z",
    },
  ],
};

const mounts: {
  root: ReturnType<typeof createRoot>;
  host: HTMLElement;
  client: InstanceType<typeof QueryClient>;
}[] = [];
afterEach(async () => {
  for (const { root, host, client } of mounts.splice(0)) {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});
async function waitFor<T>(get: () => T | undefined | null): Promise<T> {
  for (let i = 0; i < 100; i++) {
    const result = get();
    if (result) return result;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error("Timed out waiting for UI");
}

async function render() {
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    if (path === "/api/tasks/task_1") return Response.json(task);
    if (path === "/api/projects")
      return Response.json({ items: [{ id: "p1", name: "RushDino" }] });
    return Response.json({ items: [] });
  }) as typeof fetch;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  mounts.push({ root, host, client });
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/tasks/task_1"]}>
          <Routes>
            <Route path="/tasks/:id" element={<TaskDetailPage />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  await waitFor(() => host.querySelector('[aria-label="Phase 2"]'));
  return host;
}

test("execution inspection fetches with explicit session auth instead of navigating to the API", async () => {
  const saved = task.phases[1].batches[0].attempts;
  task.phases[1].batches[0].attempts = [
    {
      ...saved[0],
      scriptExecutions: [
        {
          stage: "script",
          commandTaskId: "cmd1",
          executionId: "exec1",
          state: "succeeded",
        },
      ],
    } as (typeof saved)[number],
  ];
  localStorage.setItem("rushdino.browser-session", "inspection-fixture");
  try {
    const host = await render();
    const inspect = await waitFor(() =>
      [...host.querySelectorAll<HTMLButtonElement>("button")].find(
        (button) => button.textContent === "Inspect execution",
      ),
    );
    expect(host.querySelector('a[href^="/api/"]')).toBeNull();
    let sent: RequestInit | undefined;
    const previous = globalThis.fetch;
    globalThis.fetch = (async (
      input: RequestInfo | URL,
      init?: RequestInit,
    ) => {
      if (String(input) === "/api/commands/v1/tasks/cmd1/executions/exec1") {
        sent = init;
        return Response.json({
          state: "succeeded",
          stdout: "inspection output",
        });
      }
      return previous(input, init);
    }) as typeof fetch;
    await act(async () => inspect.click());
    await waitFor(() => host.textContent?.includes("inspection output"));
    expect(new Headers(sent?.headers).get("x-rushdino-session")).toBe(
      "inspection-fixture",
    );
  } finally {
    task.phases[1].batches[0].attempts = saved;
    localStorage.clear();
  }
});

test("the header carries project, phase, request and Done when", async () => {
  const host = await render();
  const header = host.querySelector(".td-h")!;
  expect(header.querySelector("h1")?.textContent).toBe(task.title);
  expect(header.querySelector(".td-project")?.textContent).toContain(
    "RushDino",
  );
  expect(header.querySelector(".td-tag")?.textContent).toBe("Phase 2");
  expect(header.textContent).toContain(task.request);
  expect(header.querySelector(".td-dw")?.textContent).toContain(
    task.criteria[0],
  );
});

test("a fixed phase links to its Workflow; a Task-local one does not", async () => {
  const host = await render();
  const fixed = host.querySelector('[aria-label="Phase 1"]')!;
  expect(fixed.querySelector(".td-phh-t a")?.getAttribute("href")).toBe(
    "/workflows/library/release",
  );
  expect(fixed.querySelector(".td-kind")?.textContent).toBe("Fixed");
  const adaptive = host.querySelector('[aria-label="Phase 2"]')!;
  expect(adaptive.querySelector(".td-phh-t a")).toBeNull();
  expect(adaptive.querySelector(".td-kind")?.textContent).toBe("Adaptive");
});

test("steps sit on the rail with their status, time and failure", async () => {
  const host = await render();
  const toggle = host.querySelector<HTMLButtonElement>(
    '[aria-label="Phase 1"] .td-chev',
  )!;
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  await act(async () => toggle.click());
  const done = host.querySelector<HTMLElement>('[aria-label="Phase 1"] .td-s')!;
  expect(done.dataset.st).toBe("done");
  expect(done.textContent).toContain("collect prs");
  expect(done.querySelector(".td-time")?.textContent).toBe("52s");
  const failed = host.querySelector<HTMLElement>(
    '[aria-label="Phase 2"] .td-s',
  )!;
  expect(failed.dataset.st).toBe("failed");
  expect(failed.querySelector(".td-err")?.textContent).toContain(
    "HTTP 503 Service Unavailable",
  );
  expect(
    host.querySelector('[aria-label="Phase 2"] .td-runh')?.textContent,
  ).toContain("Batch 1 · Node failed");
});
