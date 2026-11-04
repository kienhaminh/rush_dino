import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { ProcessesPage } = await import("./ProcessesPage");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
const graph = {
  schemaVersion: 4,
  objective: "Original objective",
  criteria: ["Done"],
  maxConcurrency: 2,
  input: { context: "retain" },
  inputSchema: { type: "object", properties: { context: { type: "string" } } },
  nodes: [
    {
      id: "prepare",
      capability: "script",
      instructions: "Prepare result",
      dependsOn: [],
      inputs: [],
      outputs: [],
      timeoutSeconds: 3600,
      maxAttempts: 2,
      covers: ["Done"],
      script: { source: "return { result: 'ok' };" },
      validator: {
        source: "return { passed: true };",
        criteria: ["Result exists"],
      },
      inputSchema: {
        type: "object",
        properties: { context: { type: "string" }, custom: { type: "string" } },
        required: ["context", "custom"],
        additionalProperties: false,
      },
      outputSchema: {
        type: "object",
        properties: {
          result: { type: "string", description: "Retain this description" },
        },
        required: ["result"],
        additionalProperties: false,
      },
      arguments: { custom: "keep" },
    },
  ],
  edges: [
    {
      from: "__input",
      to: "prepare",
      mappings: [{ fromPointer: "/context", toPointer: "/context" }],
    },
  ],
  validator: { source: "return { passed: true };", criteria: ["Done"] },
};
const workflow = {
  id: "release",
  version: 7,
  name: "Release workflow",
  purpose: "Original objective",
  instructions: "Keep these instructions",
  completionCriteria: ["Done"],
  mode: "fixed" as const,
  reviewState: "draft" as const,
  graph,
  validator: graph.validator,
  enabled: false,
  maxNodes: 6,
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:00:00Z",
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
async function render(process: typeof workflow) {
  const updates: unknown[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (path === "/api/processes/release" && init?.method === "PUT") {
      updates.push(JSON.parse(String(init.body)));
      return Response.json(process);
    }
    return Response.json(
      path === "/api/processes" ? { items: [process] } : { items: [] },
    );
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
        <MemoryRouter>
          <ProcessesPage />
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  await waitFor(() =>
    host.querySelector('[aria-label="Edit Release workflow"]'),
  );
  return { host, updates };
}
function card() {
  return document.querySelector<HTMLElement>(
    '[role="listitem"][aria-label="Release workflow"]',
  )!;
}
async function edit() {
  await act(async () =>
    document
      .querySelector<HTMLButtonElement>('[aria-label="Edit Release workflow"]')!
      .click(),
  );
  await waitFor(() => document.querySelector("#workflow-name"));
}
function saveButton() {
  return [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent === "Save Workflow",
  )!;
}
test("cards show the step count, checks, version and attention badge", async () => {
  await render(workflow);
  expect(card().textContent).toContain("1 step");
  expect(card().textContent).toContain("1 check");
  expect(card().textContent).toContain("Version 7");
  expect(card().textContent).toContain("Draft");
  expect(
    card()
      .querySelector<HTMLAnchorElement>(".process-card-link")!
      .getAttribute("href"),
  ).toBe("/workflows/library/release");
});
test("the editor creates fixed Workflows only", async () => {
  await render(workflow);
  await edit();
  expect(document.querySelector("#workflow-mode")).toBeNull();
  expect(document.querySelector("#workflow-max-steps")).toBeNull();
  expect(document.querySelector("#workflow-initial-scripts")).toBeNull();
});
test("editing a fixed workflow retains its existing details and graph", async () => {
  const { updates } = await render(workflow);
  await edit();
  expect(saveButton().disabled).toBe(false);
  await act(async () => saveButton().click());
  const update = (await waitFor(() => updates[0])) as {
    graph: unknown;
    mode: string;
    expectedVersion: number;
  };
  expect(update).toMatchObject({
    name: workflow.name,
    purpose: workflow.purpose,
    instructions: workflow.instructions,
    completionCriteria: workflow.completionCriteria,
    enabled: false,
    maxNodes: 1,
  });
  expect(update.mode).toBe("fixed");
  expect(update.expectedVersion).toBe(7);
  expect(update.graph).toEqual(graph);
});

function task(id: string, preferred: string | null, current: string | null) {
  return {
    id,
    title: `Task ${id}`,
    preferredProcessId: preferred,
    currentProcessId: current,
    state: "running",
  };
}
test("the details page draws the saved steps and opens a step", async () => {
  globalThis.fetch = (async (input: RequestInfo | URL) =>
    Response.json(
      String(input) === "/api/processes"
        ? { items: [workflow] }
        : String(input) === "/api/tasks"
          ? {
              items: [
                task("pinned", "release", "release"),
                task("chosen", null, "release"),
                task("other", null, "other"),
              ],
            }
          : { items: [] },
    )) as typeof fetch;
  const { WorkflowDefinitionPage } = await import("./WorkflowDefinitionPage");
  const { Routes, Route } = await import("react-router-dom");
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  mounts.push({ root, host, client });
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/workflows/library/release"]}>
          <Routes>
            <Route
              path="/workflows/library/:id"
              element={<WorkflowDefinitionPage />}
            />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  const step = await waitFor(() =>
    host.querySelector<HTMLButtonElement>(".workflow-node"),
  );
  expect(host.querySelectorAll(".workflow-node")).toHaveLength(1);
  expect(step.textContent).toContain("Starts first");
  expect(host.querySelector(".workflow-status-icon")).toBeNull();
  expect(step.className).not.toContain("workflow-node-pending");
  await act(async () => step.click());
  expect(host.querySelector(".wd-node h3")?.textContent).toBe("prepare");
  expect(host.textContent).toContain("Prepare result");
  expect(host.textContent).toContain("Result exists");
  const tasksTab = [...host.querySelectorAll<HTMLElement>('[role="tab"]')].find(
    (tab) => tab.textContent?.startsWith("Tasks"),
  )!;
  expect(tasksTab.textContent).toBe("Tasks 2");
  await act(async () => tasksTab.click());
  const tasks = await waitFor(() =>
    host.querySelector('[aria-label="Tasks using this Workflow"]'),
  );
  expect(
    [...tasks.querySelectorAll("b")].map((item) => item.textContent),
  ).toEqual(["Task pinned", "Task chosen"]);
});
