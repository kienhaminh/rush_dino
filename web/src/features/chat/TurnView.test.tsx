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
const { ActiveTurn, UserTurn } = await import("./TurnView");
const { shortRunError } = await import("./runError");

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
