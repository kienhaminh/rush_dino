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

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

/** Opens a kit Select and picks the option with this label. */
async function choose(trigger: HTMLElement, label: string) {
  await act(async () => trigger.click());
  const option = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((item) => item.textContent === label);
  expect(option).toBeDefined();
  await act(async () => option!.click());
}

function buttonByText(root: ParentNode, text: string) {
  return Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find(
    (btn) => btn.textContent?.trim() === text,
  );
}

const drawer = () =>
  document.querySelector<HTMLElement>('[data-slot="sheet-content"]');

type Call = { url: string; method: string; body?: string };

/** Mounts the Board on a fake /api/tasks server holding one task. */
async function mountBoard(overrides: Partial<BotTask> = {}) {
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
      expectedProof: "https://example.test/pr/1",
      labels: ["security"],
      createdBy: "main",
      createdAt: "2026-11-26T09:00:00Z",
      updatedAt: "2026-11-26T10:30:00Z",
      ...overrides,
    },
  ];
  const calls: Call[] = [];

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
    if (url === "/api/tasks/task-1" && method === "DELETE") {
      tasks = [];
      return Response.json({ deleted: true, id: "task-1" });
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
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <BoardPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  await settle();

  return {
    host,
    calls,
    async unmount() {
      await act(async () => root.unmount());
      host.remove();
      client.clear();
      globalThis.fetch = originalFetch;
    },
  };
}

test("BoardPage renders Kanban columns, moves, dispatches, and filters tasks", async () => {
  const { host, calls, unmount } = await mountBoard();
  try {
    for (const label of [
      "Backlog",
      "In Progress",
      "Review",
      "Blocked",
      "Done",
    ]) {
      expect(
        host.querySelector(`section[aria-label="${label} column"]`),
      ).not.toBeNull();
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
    await settle();
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1/dispatch" && call.method === "POST",
      ),
    ).toBe(true);
    // Changing a card's controls does not open the drawer.
    expect(drawer()).toBeNull();

    // Quick status select moves task via PATCH /api/tasks/task-1.
    await choose(
      host.querySelector<HTMLElement>('[aria-label="Status for Review PRs"]')!,
      "Done",
    );
    await settle();
    expect(drawer()).toBeNull();
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1" &&
          call.method === "PATCH" &&
          call.body === JSON.stringify({ status: "done" }),
      ),
    ).toBe(true);

    // Dragging the card onto Blocked moves it there.
    const card = host.querySelector<HTMLElement>("article.board-card")!;
    const blocked = host.querySelector<HTMLElement>(
      'section[aria-label="Blocked column"]',
    )!;
    await act(async () => {
      card.dispatchEvent(new Event("dragstart", { bubbles: true }));
    });
    await act(async () => {
      blocked.dispatchEvent(new Event("dragover", { bubbles: true }));
    });
    await act(async () => {
      blocked.dispatchEvent(new Event("drop", { bubbles: true }));
    });
    await settle();
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1" &&
          call.method === "PATCH" &&
          call.body === JSON.stringify({ status: "blocked" }),
      ),
    ).toBe(true);
    expect(blocked.querySelector("article.board-card")?.textContent).toContain(
      "Review PRs",
    );

    // Filter to Unassigned hides the assigned task.
    await act(async () => buttonByText(host, "Unassigned")!.click());
    expect(host.textContent).not.toContain("Review PRs");
  } finally {
    await unmount();
  }
});

test("a card opens the task drawer with its fields; Esc and Close close it", async () => {
  const { host, unmount } = await mountBoard();
  try {
    const title = buttonByText(host, "Review PRs")!;
    await act(async () => title.click());
    await settle();

    const panel = drawer()!;
    expect(panel).not.toBeNull();
    expect(panel.getAttribute("role")).toBe("dialog");
    const text = panel.textContent ?? "";
    for (const expected of [
      "task-1",
      "Backlog",
      "Review PRs",
      "Assignee",
      "Scout",
      "Created by",
      "Dino",
      "High",
      "https://example.test/pr/1",
      "security",
      "Check recent security diffs",
    ]) {
      expect(text).toContain(expected);
    }
    expect(panel.querySelectorAll("time").length).toBe(2);
    expect(buttonByText(panel, "Dispatch to Scout")).toBeDefined();

    await act(async () => {
      document.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
      );
    });
    await settle();
    expect(drawer()).toBeNull();

    await act(async () => title.click());
    await settle();
    await act(async () =>
      drawer()!
        .querySelector<HTMLButtonElement>('[aria-label="Close task"]')!
        .click(),
    );
    await settle();
    expect(drawer()).toBeNull();
  } finally {
    await unmount();
  }
});

test("the drawer edits, dispatches and deletes the task", async () => {
  const { host, calls, unmount } = await mountBoard();
  try {
    await act(async () => buttonByText(host, "Review PRs")!.click());
    await settle();

    // Dispatch from the drawer sends the assignee.
    await act(async () =>
      buttonByText(drawer()!, "Dispatch to Scout")!.click(),
    );
    await settle();
    expect(
      calls.some(
        (call) =>
          call.url === "/api/tasks/task-1/dispatch" &&
          call.body === JSON.stringify({ agentId: "scout" }),
      ),
    ).toBe(true);
    // The read view follows the live task.
    expect(drawer()!.textContent).toContain("In Progress");

    // Edit: Save is disabled without a title, then PATCHes every field.
    await act(async () => buttonByText(drawer()!, "Edit")!.click());
    const titleInput =
      drawer()!.querySelector<HTMLInputElement>("#board-task-title")!;
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    const type = async (input: HTMLInputElement, value: string) =>
      act(async () => {
        setValue.call(input, value);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    await type(titleInput, "  ");
    expect(buttonByText(drawer()!, "Save task")!.disabled).toBe(true);
    await type(titleInput, "Review open PRs");
    await type(
      drawer()!.querySelector<HTMLInputElement>("#board-task-labels")!,
      "security, triage",
    );
    await choose(
      drawer()!.querySelector<HTMLElement>('[aria-label="Task priority"]')!,
      "Urgent",
    );
    await act(async () => buttonByText(drawer()!, "Save task")!.click());
    await settle();
    const save = calls.find(
      (call) => call.method === "PATCH" && call.body?.includes("Review open"),
    );
    expect(save).toBeDefined();
    expect(JSON.parse(save!.body!)).toEqual({
      title: "Review open PRs",
      description: "Check recent security diffs",
      status: "in_progress",
      priority: "urgent",
      assignedAgent: "scout",
      expectedProof: "https://example.test/pr/1",
      labels: ["security", "triage"],
    });
    expect(drawer()!.textContent).toContain("Review open PRs");
    expect(drawer()!.querySelector("#board-task-title")).toBeNull();

    // Delete asks first, then DELETEs and closes the drawer.
    await act(async () => buttonByText(drawer()!, "Delete")!.click());
    expect(calls.some((call) => call.method === "DELETE")).toBe(false);
    await act(async () => buttonByText(drawer()!, "Confirm delete")!.click());
    await settle();
    expect(
      calls.some(
        (call) => call.url === "/api/tasks/task-1" && call.method === "DELETE",
      ),
    ).toBe(true);
    expect(drawer()).toBeNull();
    expect(host.textContent).not.toContain("Review open PRs");
  } finally {
    await unmount();
  }
});
