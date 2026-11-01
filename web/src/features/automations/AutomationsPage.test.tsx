import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { AutomationsPage } = await import("./AutomationsPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const base = {
  description: "",
  timezone: "UTC",
  reentrant: false,
  lastRunAt: null,
  lastError: null,
  createdAt: "2026-11-01T00:00:00Z",
  updatedAt: "2026-11-01T00:00:00Z",
  failingRunIds: [],
  pausedAt: null,
};

const jobs = [
  {
    ...base,
    id: "cron_dep",
    name: "Dependency health check",
    schedule: { kind: "cron", expr: "0 10 * * 1" },
    target: { kind: "agent_turn", message: "Check dependencies" },
    enabled: false,
    state: "paused",
    nextRunAt: null,
    consecutiveFailures: 3,
    pausedReason: "auto_paused_failures",
  },
  {
    ...base,
    id: "cron_digest",
    name: "Morning digest",
    schedule: { kind: "every", interval_seconds: 14_400 },
    target: { kind: "workflow_run", workflow_id: "wf_1" },
    enabled: true,
    state: "active",
    nextRunAt: "2999-01-01T00:00:00Z",
    consecutiveFailures: 0,
    pausedReason: null,
  },
];

type Call = { method: string; path: string };

async function render() {
  const calls: Call[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    calls.push({ method, path });
    const body = (() => {
      if (path === "/api/cron") return { items: jobs };
      if (path.startsWith("/api/cron/cron_dep/runs"))
        return {
          items: ["error", "error", "error"].map((status, index) => ({
            id: `run_${index}`,
            status,
          })),
        };
      if (path.includes("/runs")) return { items: [] };
      if (path === "/api/workflows")
        return { items: [{ workflowId: "wf_1", objective: "Release notes" }] };
      if (path === "/api/system/kill-switch") return { engaged: false };
      if (method === "POST") return jobs[0];
      return {};
    })();
    return new Response(JSON.stringify(body), { status: 200 });
  }) as typeof fetch;
  const host = document.body.appendChild(document.createElement("div"));
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  await act(async () =>
    createRoot(host).render(
      <QueryClientProvider client={client}>
        <AutomationsPage />
      </QueryClientProvider>,
    ),
  );
  for (let i = 0; i < 5; i += 1)
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  return { host, calls };
}

test("lists automations with their schedule, target and status", async () => {
  const { host } = await render();
  const rows = [...host.querySelectorAll("tbody tr")].map((row) =>
    [...row.querySelectorAll("td")].slice(0, 4).map((cell) => cell.textContent),
  );
  expect(rows).toEqual([
    [
      "Dependency health check",
      "Agent turnCheck dependencies",
      "Every Monday at 10:00",
      "Auto-paused",
    ],
    ["Morning digest", "WorkflowRelease notes", "Every 4 hours", rows[1]![3]!],
  ]);
  expect(rows[1]![3]).toStartWith("in ");
  const tabs = [...host.querySelectorAll('[role="tab"]')].map(
    (tab) => tab.textContent,
  );
  expect(tabs).toEqual(["All2", "Active1", "Paused1"]);
  const dots = host.querySelector('tbody tr [role="img"]');
  expect(dots?.getAttribute("aria-label")).toBe(
    "Last 7 runs: Failed, Failed, Failed, No run, No run, No run, No run",
  );
});

test("the auto-pause banner resumes its automation", async () => {
  const { host, calls } = await render();
  const banner = [...host.querySelectorAll('[role="alert"]')].find((node) =>
    node.textContent?.includes("auto-paused after 3 failures"),
  );
  expect(banner).toBeTruthy();
  const resume = [...banner!.querySelectorAll("button")].find(
    (button) => button.textContent === "Resume",
  )!;
  await act(async () => resume.click());
  expect(calls).toContainEqual({
    method: "POST",
    path: "/api/cron/cron_dep/resume",
  });
});
