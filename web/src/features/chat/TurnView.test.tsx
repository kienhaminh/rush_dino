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
  return host;
}

for (const traceId of [undefined, "tr_1"]) {
  test(`working status stays compact ${traceId ? "with" : "without"} a trace`, async () => {
    const host = await render(<ActiveTurn traceId={traceId} />);
    expect(
      host.querySelector('[aria-label="RushDino is working"]'),
    ).not.toBeNull();
    expect(host.querySelector(".thinking-trace")).toBeNull();
    expect(!!host.querySelector('[aria-label="View message trace"]')).toBe(
      !!traceId,
    );
  });
}

test("an agent answer uses a surface bubble with trace access only on demand", async () => {
  const host = await render(
    <AgentTurn
      message={{
        id: "m1",
        role: "assistant",
        content: "All 6 recovery tests pass.",
        created_at: "2026-10-20T15:00:08Z",
        traceId: "tr_1",
      }}
    />,
  );
  expect(host.querySelector(".thinking-trace")).toBeNull();
  expect(host.textContent).not.toContain("Worked for");
  expect(
    host.querySelector('[aria-label="View message trace"]'),
  ).not.toBeNull();
  const answer = host.querySelector("[data-agent-answer]");
  expect(answer?.textContent).toContain("All 6 recovery tests pass.");
  expect(
    answer?.closest('[data-slot="bubble"]')?.getAttribute("data-variant"),
  ).toBe("default");
});

test("a delivered progress message renders Markdown without a final answer", async () => {
  const host = await render(
    <AgentTurn
      message={{
        id: "m2",
        role: "assistant",
        content: "Checking **teammates**.",
        created_at: "2026-10-20T15:00:08Z",
        traceId: "tr_1",
      }}
    />,
  );
  expect(host.querySelector("[data-agent-answer] strong")?.textContent).toBe(
    "teammates",
  );
  expect(host.querySelector(".thinking-step")).toBeNull();
});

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
  const host = await render(<UserTurn message={outgoing} sending />);
  expect(host.querySelector('[aria-label="You: hello"]')).not.toBeNull();
  expect(host.querySelector('[role="status"]')?.textContent).toBe("Sending…");
  expect(host.querySelector("[data-pinned]")).not.toBeNull();
});

test("a message that was not sent offers Retry", async () => {
  let retried = 0;
  const host = await render(
    <UserTurn
      message={outgoing}
      error='HTTP 429: {"error":{"message":"Slow down."}}'
      onRetry={() => retried++}
    />,
  );
  expect(host.querySelector('[role="alert"]')?.textContent).toBe(
    "Not sent · Slow down.",
  );
  const retry = [...host.querySelectorAll("button")].find(
    (button) => button.textContent === "Retry",
  );
  await act(async () => retry?.click());
  expect(retried).toBe(1);
});

test("without Developer mode a message has no trace button", async () => {
  localStorage.removeItem("rushdino-web-developer-mode-v1");
  try {
    const host = await render(<ActiveTurn traceId="tr_1" />);
    expect(host.querySelector('[aria-label="View message trace"]')).toBeNull();
  } finally {
    localStorage.setItem("rushdino-web-developer-mode-v1", "on");
  }
});
