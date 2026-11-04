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
const legacy = {
  id: "legacy",
  version: 7,
  name: "Legacy workflow",
  purpose: "Original objective",
  instructions: "Keep these instructions",
  completionCriteria: ["Done"],
  mode: null,
  graph: null as typeof graph | null,
  validator: null,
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
async function render(process: typeof legacy) {
  const updates: unknown[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (path === "/api/processes/legacy" && init?.method === "PUT") {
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
    host.querySelector('[aria-label="Edit Legacy workflow"]'),
  );
  return { host, updates };
}
async function edit() {
  await act(async () =>
    document
      .querySelector<HTMLButtonElement>('[aria-label="Edit Legacy workflow"]')!
      .click(),
  );
  await waitFor(() => document.querySelector("#workflow-mode"));
}
async function chooseMode(name: string) {
  await act(async () =>
    document.querySelector<HTMLElement>("#workflow-mode")!.click(),
  );
  const option = await waitFor(() =>
    [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
      (item) => item.textContent === name,
    ),
  );
  await act(async () => option.click());
}
async function fill(selector: string, value: string) {
  const input = document.querySelector<HTMLTextAreaElement>(selector)!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      "value",
    )!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
function saveButton() {
  return [...document.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent === "Save Workflow",
  )!;
}
test("legacy nodes show their actual capability and batch limits", async () => {
  const legacyGraph = {
    ...graph,
    nodes: [{ ...graph.nodes[0]!, capability: "agent_session" }],
  };
  const { host } = await render({ ...legacy, graph: legacyGraph });
  expect(host.textContent).toContain("Agent session");
  expect(host.textContent).not.toContain("Script steps");
  expect(host.textContent).toContain("6 steps per batch");
});
test("legacy workflow requires a supported mode and validator before conversion", async () => {
  const { host, updates } = await render(legacy);
  expect(host.textContent).toContain("Guided · legacy");
  await edit();
  expect(saveButton().disabled).toBe(true);
  await act(async () =>
    document.querySelector<HTMLElement>("#workflow-mode")!.click(),
  );
  const options = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].map((item) => item.textContent);
  expect(options).toEqual([
    "Fixed script workflow",
    "Adaptive script workflow",
  ]);
  await act(async () =>
    document.querySelector<HTMLElement>('[role="option"]:last-child')!.click(),
  );
  expect(saveButton().disabled).toBe(true);
  await fill("#workflow-validator-source", "return { passed: true };");
  expect(saveButton().disabled).toBe(false);
  await act(async () => saveButton().click());
  await waitFor(() => updates[0]);
  expect(updates[0]).toMatchObject({
    name: legacy.name,
    purpose: legacy.purpose,
    instructions: legacy.instructions,
    completionCriteria: legacy.completionCriteria,
    enabled: false,
    maxNodes: 6,
    expectedVersion: 7,
    mode: "adaptive",
    graph: null,
  });
});
test("converting a legacy graph retains its existing details and graph", async () => {
  const { updates } = await render({ ...legacy, graph });
  await edit();
  await chooseMode("Adaptive script workflow");
  const toggle = document.querySelector<HTMLInputElement>(
    "#workflow-initial-scripts",
  )!;
  expect(toggle.disabled).toBe(true);
  expect(toggle.checked).toBe(true);
  expect(saveButton().disabled).toBe(false);
  await act(async () => saveButton().click());
  const update = (await waitFor(() => updates[0])) as {
    graph: unknown;
    mode: string;
    expectedVersion: number;
  };
  expect(update.mode).toBe("adaptive");
  expect(update.expectedVersion).toBe(7);
  expect(update.graph).toEqual(graph);
});
test.each([
  { ...graph, schemaVersion: 3 },
  { ...graph, nodes: [] },
])(
  "an unsupported legacy graph is explained and cannot be saved",
  async (unsupportedGraph) => {
    const { updates } = await render({ ...legacy, graph: unsupportedGraph });
    await edit();
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      "cannot be converted",
    );
    await chooseMode("Adaptive script workflow");
    expect(saveButton().disabled).toBe(true);
    await act(async () => saveButton().click());
    expect(updates).toHaveLength(0);
  },
);

test.each([
  { timeoutSeconds: 3601, maxAttempts: 2, limit: "3600" },
  { timeoutSeconds: 3600, maxAttempts: 3, limit: "2" },
])(
  "legacy graph with unsupported execution limits is explained and cannot be saved",
  async ({ timeoutSeconds, maxAttempts, limit }) => {
    const incompatible = {
      ...graph,
      nodes: [{ ...graph.nodes[0]!, timeoutSeconds, maxAttempts }],
    };
    const { updates } = await render({ ...legacy, graph: incompatible });
    await edit();
    await chooseMode("Adaptive script workflow");
    const alert = document.querySelector('[role="alert"]')?.textContent ?? "";
    expect(alert).toContain("prepare");
    expect(alert).toContain(limit);
    expect(saveButton().disabled).toBe(true);
    await act(async () => saveButton().click());
    expect(updates).toHaveLength(0);
  },
);
