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
  const tasks: BotTask[] = [
    {
      id: "task-1",
      title: "Review PRs",
      description: "Check recent security diffs",
      status: "backlog",
      priority: "high",
      assignedAgent: "scout",
      position: 0,
      expectedProof: "https://example.test/pr/1",
      labels: ["security", "build:session-123"],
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

test("BoardPage renders read-only Kanban columns, hides internal codes and manual controls, and filters tasks", async () => {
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
      host.querySelector('button[aria-label="Dispatch Review PRs"]'),
    ).toBeNull();
    expect(
      host.querySelector('[aria-label="Status for Review PRs"]'),
    ).toBeNull();
    expect(
      Array.from(host.querySelectorAll("button")).some((btn) =>
        btn.textContent?.includes("New task"),
      ),
    ).toBe(false);

    const card = host.querySelector<HTMLElement>("article")!;
    expect(card.getAttribute("draggable")).toBeNull();
    expect(host.textContent).toContain("Review PRs");
    expect(host.textContent).toContain("security");
    expect(host.textContent).not.toContain("build:session-123");
    expect(host.textContent).not.toContain("task-1");

    // Compact filter bar uses multi-select triggers instead of an inline bot pill row.
    expect(host.querySelector('[role="group"][aria-label="Filter by bot"]')).toBeNull();
    const botFilterTrigger = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Filter by bot"]',
    )!;
    const priorityFilterTrigger = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Filter by priority"]',
    )!;
    expect(botFilterTrigger.textContent?.trim()).toBe("All bots");
    expect(priorityFilterTrigger.textContent?.trim()).toBe("All priorities");

    // Multi-select bots: Unassigned hides Scout's task, then adding Scout brings it back.
    await act(async () => botFilterTrigger.click());
    await settle();
    const botListbox = () =>
      document.querySelector<HTMLElement>('[role="listbox"][aria-label="Filter by bot"]')!;
    await act(async () => buttonByText(botListbox(), "Unassigned")!.click());
    expect(host.textContent).not.toContain("Review PRs");
    expect(botFilterTrigger.textContent?.trim()).toBe("Unassigned");

    await act(async () => buttonByText(botListbox(), "Scout")!.click());
    expect(host.textContent).toContain("Review PRs");
    expect(botFilterTrigger.textContent?.trim()).toBe("2 bots");

    await act(async () => buttonByText(host, "Reset")!.click());
    expect(botFilterTrigger.textContent?.trim()).toBe("All bots");

    // Multi-select priorities: Low hides High task, then adding High brings it back.
    await act(async () => priorityFilterTrigger.click());
    await settle();
    const priorityListbox = () =>
      document.querySelector<HTMLElement>(
        '[role="listbox"][aria-label="Filter by priority"]',
      )!;
    await act(async () => buttonByText(priorityListbox(), "Low")!.click());
    expect(host.textContent).not.toContain("Review PRs");
    await act(async () => buttonByText(priorityListbox(), "High")!.click());
    expect(host.textContent).toContain("Review PRs");
    expect(priorityFilterTrigger.textContent?.trim()).toBe("2 priorities");

    expect(
      calls.some(
        (call) => call.method === "POST" || call.method === "PATCH" || call.method === "DELETE",
      ),
    ).toBe(false);
  } finally {
    await unmount();
  }
});

test("a card opens the read-only task drawer without task ID or mutation actions; Esc and Close close it", async () => {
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
    expect(text).not.toContain("task-1");
    expect(text).not.toContain("build:session-123");
    expect(panel.querySelectorAll("time").length).toBe(2);
    expect(buttonByText(panel, "Dispatch to Scout")).toBeUndefined();
    expect(buttonByText(panel, "Edit")).toBeUndefined();
    expect(buttonByText(panel, "Delete")).toBeUndefined();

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
