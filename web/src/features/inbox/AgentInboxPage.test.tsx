import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { AgentInboxPage } = await import("./AgentInboxPage");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const summary = (id: string, title: string, state: string, phases: number) => ({
  id,
  version: 1,
  title,
  request: `${title} request`,
  criteria: [],
  projectId: "p1",
  preferredProcessId: null,
  workflowSelection: "auto",
  state,
  reason: null,
  result: null,
  currentProcessName: null,
  currentProcessId: null,
  phaseCount: phases,
  startedAt: "2026-01-01T00:00:00Z",
  createdAt: "2026-01-01T00:00:00Z",
  updatedAt: "2026-01-01T00:05:00Z",
  preparation: null,
});
const tasks = [
  summary("t_run", "Release notes people actually read", "running", 2),
  summary("t_done", "Review the setup guide", "completed", 1),
];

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
  localStorage.clear();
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

async function render(entry: string) {
  localStorage.setItem("rushdino.inbox.view", "list");
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    const task = tasks.find((item) => path === `/api/tasks/${item.id}`);
    if (task) return Response.json({ ...task, phases: [] });
    if (path.startsWith("/api/tasks")) return Response.json({ items: tasks });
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
        <MemoryRouter initialEntries={[entry]}>
          <Routes>
            <Route path="/inbox" element={<AgentInboxPage />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  await waitFor(() => host.querySelector(".aic-dt h1"));
  return host;
}

test("the List shows Tasks beside the first Task's details", async () => {
  const host = await render("/inbox");
  const rows = [...host.querySelectorAll<HTMLElement>(".aic-row")];
  expect(rows.map((row) => row.querySelector("b")?.textContent)).toEqual([
    "Release notes people actually read",
    "Review the setup guide",
  ]);
  expect(rows[0]!.getAttribute("aria-current")).toBe("true");
  const strip = rows[0]!.querySelector(".aic-strip")!;
  expect(
    [...strip.querySelectorAll("i")].map((mark) => mark.dataset.st),
  ).toEqual(["done", "run", "next"]);
  expect(strip.textContent).toBe("Phase 2");
  expect(host.querySelector(".aic-dt h1")?.textContent).toBe(
    "Release notes people actually read",
  );
  expect(host.querySelector(".aic-dt .feature-page-header")).toBeNull();
});

test("choosing a row shows that Task", async () => {
  const host = await render("/inbox");
  const second = host.querySelectorAll<HTMLButtonElement>(".aic-row")[1]!;
  await act(async () => second.click());
  await waitFor(
    () =>
      host.querySelector(".aic-dt h1")?.textContent ===
      "Review the setup guide",
  );
  expect(second.getAttribute("aria-current")).toBe("true");
});
