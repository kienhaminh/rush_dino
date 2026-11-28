import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
// These tests cover the diagnostic tools, which Developer mode shows.
localStorage.setItem("rushdino-web-developer-mode-v1", "on");
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ActiveTurn, AgentTurn, UserTurn } = await import("./TurnView");
const { shortRunError } = await import("../state/runError");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const start = Date.parse("2026-10-20T15:00:00Z");

async function render(node: React.ReactNode) {
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>{node}</MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  return {
    host,
    close: async () => {
      await act(async () => view.unmount());
      host.remove();
    },
  };
}

for (const traceId of [undefined, "tr_1"]) {
  test(`working status stays compact ${traceId ? "with" : "without"} a trace`, async () => {
    const view = await render(<ActiveTurn traceId={traceId} />);
    try {
      expect(
        view.host.querySelector('[aria-label="RushDino is working"]'),
      ).not.toBeNull();
      expect(
        !!view.host.querySelector('[aria-label="View message trace"]'),
      ).toBe(!!traceId);
    } finally {
      await view.close();
    }
  });
}

test("a run error keeps only the provider's message", () => {
  const raw =
    'provider error (rate_limited): HTTP 429 Too Many Requests: {"error":{"message":"Rate limit exceeded. Retry after 4s.","type":"rate_limit_exceeded"}}';
  expect(shortRunError(raw)).toBe("Rate limit exceeded. Retry after 4s.");
  expect(shortRunError("HTTP 502: <html>")).toBe("HTTP 502: <html>");
  expect(shortRunError("provider error: [1,2]")).toBe("provider error");
  expect(shortRunError("timed out")).toBe("timed out");
});

const outgoing = {
  id: "outgoing",
  role: "user",
  content: "hello",
  created_at: new Date(start).toISOString(),
};

test("a message being sent shows at once, marked Sending", async () => {
  const view = await render(<UserTurn message={outgoing} sending />);
  try {
    expect(view.host.querySelector('[aria-label="You: hello"]')).not.toBeNull();
    expect(view.host.querySelector('[role="status"]')?.textContent).toBe(
      "Sending…",
    );
    expect(view.host.querySelector("[data-pinned]")).not.toBeNull();
  } finally {
    await view.close();
  }
});

test("a message that was not sent offers Retry", async () => {
  let retried = 0;
  const view = await render(
    <UserTurn
      message={outgoing}
      error='HTTP 429: {"error":{"message":"Slow down."}}'
      onRetry={() => retried++}
    />,
  );
  try {
    expect(view.host.querySelector('[role="alert"]')?.textContent).toBe(
      "Not sent · Slow down.",
    );
    const retry = [...view.host.querySelectorAll("button")].find(
      (button) => button.textContent === "Retry",
    );
    await act(async () => retry?.click());
    expect(retried).toBe(1);
  } finally {
    await view.close();
  }
});

test("without Developer mode a message has no trace button", async () => {
  localStorage.removeItem("rushdino-web-developer-mode-v1");
  const view = await render(<ActiveTurn traceId="tr_1" />);
  try {
    expect(
      view.host.querySelector('[aria-label="View message trace"]'),
    ).toBeNull();
  } finally {
    await view.close();
    localStorage.setItem("rushdino-web-developer-mode-v1", "on");
  }
});

test("UserTurn places 3-dot actions on the left with no hover footer", async () => {
  const userMessage = {
    id: "user-msg-42",
    role: "user",
    content: "Hello Dino",
    created_at: new Date(start).toISOString(),
  };
  const view = await render(<UserTurn message={userMessage} />);
  try {
    expect(view.host.querySelector('[data-slot="message-footer"]')).toBeNull();
    const row = view.host.querySelector("div.flex.items-center.justify-end");
    expect(row).not.toBeNull();
    const first = row!.firstElementChild as HTMLElement | null;
    const second = row!.lastElementChild as HTMLElement | null;
    expect(
      first?.querySelector('[aria-label="Message actions"]'),
    ).not.toBeNull();
    expect(second?.dataset.slot).toBe("bubble");
  } finally {
    await view.close();
  }
});

test("AgentTurn places 3-dot actions on the right and popup menu copies content and ID", async () => {
  const copied: string[] = [];
  const originalClipboard = navigator.clipboard;
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: {
      writeText: async (text: string) => {
        copied.push(text);
      },
    },
  });
  const agentMessage = {
    id: "agent-msg-99",
    role: "assistant",
    content: "All checks passed.",
    created_at: new Date(start).toISOString(),
  };
  const view = await render(<AgentTurn message={agentMessage} />);
  try {
    expect(view.host.querySelector('[data-slot="message-footer"]')).toBeNull();
    const row = view.host.querySelector("div.flex.max-w-full.min-w-0.items-center");
    expect(row).not.toBeNull();
    const first = row!.firstElementChild as HTMLElement | null;
    const trigger = row!.lastElementChild?.querySelector<HTMLElement>(
      '[aria-label="Message actions"]',
    );
    expect(first?.dataset.slot).toBe("bubble");
    expect(trigger).not.toBeNull();

    await act(async () => trigger!.click());
    const items = [...document.body.querySelectorAll('[data-slot="dropdown-menu-item"]')];
    const copyItem = items.find((el) => el.textContent?.trim() === "Copy") as
      | HTMLElement
      | undefined;
    expect(copyItem).toBeDefined();
    await act(async () => copyItem!.click());

    await act(async () => trigger!.click());
    const itemsAfter = [...document.body.querySelectorAll('[data-slot="dropdown-menu-item"]')];
    const copyIdItem = itemsAfter.find((el) => el.textContent?.trim() === "Copy ID") as
      | HTMLElement
      | undefined;
    expect(copyIdItem).toBeDefined();
    await act(async () => copyIdItem!.click());

    expect(copied).toEqual(["All checks passed.", "agent-msg-99"]);
  } finally {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: originalClipboard,
    });
    await view.close();
  }
});
