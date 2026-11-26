import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import type { BotTask } from "./api";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { BoardPage } = await import("./BoardPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("BoardPage renders Kanban columns, moves, dispatches, and filters tasks", async () => {
  const originalFetch = globalThis.fetch;
  let tasks: BotTask[] = [
    {
      id: "task-1",
      title: "Review PRs",
      description: "Check recent security diffs",
      status: "backlog",
      priority: "high",
      assignedAgent: "scout",
      position: 0,
      labels: ["security"],
      createdBy: "operator",
      createdAt: "2026-11-26T00:00:00Z",
      updatedAt: "2026-11-26T00:00:00Z",
    },
  ];
  const calls: { url: string; method: string; body?: string }[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });

    if (url === "/api/agents" && method === "GET") {
      return Response.json({
        items: [
          {
            id: "scout",
            name: "Scout",
            description: "Research specialist",
            emoji: "S",
            workspace: "/tmp/scout",
          },
        ],
      });
    }
    if (url === "/api/tasks" && method === "GET") {
      return Response.json({ items: tasks });
    }
    if (url === "/api/tasks/task-1" && method === "PATCH") {
      const parsed = JSON.parse(body ?? "{}");
      tasks = tasks.map((item) =>
        item.id === "task-1" ? { ...item, ...parsed } : item,
      );
      return Response.json(tasks.find((item) => item.id === "task-1"));
    }
    if (url === "/api/tasks/task-1/dispatch" && method === "POST") {
      tasks = tasks.map((item) =>
        item.id === "task-1"
          ? { ...item, status: "in_progress", lastMessageId: "msg-99" }
          : item,
      );
      return Response.json({
        task: tasks.find((item) => item.id === "task-1"),
        messageId: "msg-99",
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
          <MemoryRouter>
            <BoardPage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });

    for (const label of ["Backlog", "In Progress", "Review", "Blocked", "Done"]) {
      expect(host.querySelector(`section[aria-label="${label} column"]`)).not.toBeNull();
    }
    expect(host.querySelector('button[aria-label^="Add task to"]')).toBeNull();
    expect(
      Array.from(host.querySelectorAll("button")).some((btn) =>
        btn.textContent?.includes("New task"),
      ),
    ).toBe(false);
    expect(host.textContent).toContain("Review PRs");

    // Dispatch button moves task to In Progress via POST /api/tasks/task-1/dispatch.
    const dispatchBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Dispatch Review PRs"]',
    )!;
    expect(dispatchBtn).not.toBeNull();
    await act(async () => dispatchBtn.click());
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1/dispatch" && call.method === "POST",
      ),
    ).toBe(true);

    // Quick status select moves task via PATCH /api/tasks/task-1.
    const statusSelect = host.querySelector<HTMLSelectElement>(
      'select[aria-label="Status for Review PRs"]',
    )!;
    const selectSetter = Object.getOwnPropertyDescriptor(
      HTMLSelectElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      selectSetter.call(statusSelect, "done");
      statusSelect.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1" &&
          call.method === "PATCH" &&
          call.body === JSON.stringify({ status: "done" }),
      ),
    ).toBe(true);

    // Filter to Unassigned hides the assigned task.
    const unassignedBtn = Array.from(host.querySelectorAll("button")).find(
      (btn) => btn.textContent?.trim() === "Unassigned",
    )!;
    await act(async () => unassignedBtn.click());
    expect(host.textContent).not.toContain("Review PRs");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
    globalThis.fetch = originalFetch;
  }
});
