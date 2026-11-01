import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ActiveTurn, AgentTurn, UserTurn } = await import("./TurnView");
const { shortRunError } = await import("./runError");
type Span = import("./MessageTrace").Span;
type Trace = import("./MessageTrace").Trace;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const start = Date.parse("2026-10-20T15:00:00Z");

function span(id: string, status: string, durationMs: number | null): Span {
  return {
    spanId: id,
    parentSpanId: id === "root" ? null : "root",
    kind: id === "root" ? "request" : "tool_call",
    name: id === "root" ? "request" : "grep",
    status,
    provider: null,
    model: null,
    agentId: null,
    failureClass: null,
    conversationId: null,
    workflowId: null,
    nodeAttemptId: null,
    cronJobId: null,
    projectId: null,
    epochId: null,
    authMethod: null,
    retentionPin: false,
    durationMs,
    promptTokens: null,
    completionTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    costMicroUsd: null,
    startedAt: new Date(start).toISOString(),
    endedAt: null,
    inputExcerpt: JSON.stringify({ pattern: "journal_lock" }),
    outputExcerpt: null,
    attributes: null,
  };
}

function trace(status: string, durationMs: number | null): Trace {
  const root = span("root", status, durationMs);
  return {
    traceId: "tr_1",
    root: { span: root, children: [] },
    spans: [root, span("s1", "ok", 300)],
  };
}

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

test("a run in flight shows its live steps once the trace has a root", async () => {
  const host = await render(<ActiveTurn trace={trace("running", null)} />);
  expect(host.querySelector(".thinking-header")?.textContent).toContain(
    "Working",
  );
  expect(host.querySelector(".typing-dots")).toBeNull();
});

test("a run whose trace is not written yet shows the typing dots", async () => {
  const host = await render(<ActiveTurn trace={undefined} />);
  expect(host.querySelector(".typing-dots")).not.toBeNull();
  expect(host.querySelector(".thinking-trace")).toBeNull();
});

test("a finished answer sits open under a folded 'Worked for' header", async () => {
  const host = await render(
    <AgentTurn
      message={{
        id: "m1",
        role: "assistant",
        content: "All 6 recovery tests pass.",
        created_at: "2026-10-20T15:00:08Z",
        traceId: "tr_1",
      }}
      trace={trace("ok", 8000)}
    />,
  );
  const header = host.querySelector(".thinking-header");
  expect(header?.textContent).toContain("Worked for 8s");
  expect(header?.getAttribute("aria-expanded")).toBe("false");
  const answer = host.querySelector("[data-agent-answer]");
  expect(answer?.textContent).toContain("All 6 recovery tests pass.");
  expect(answer?.closest('[data-slot="bubble"]')).toBeNull();
});

test("what Dino said before a tool call reads among the steps, before that call", async () => {
  const host = await render(
    <AgentTurn
      message={{
        id: "m2",
        role: "assistant",
        content: "You have 1 project.",
        created_at: "2026-10-20T15:00:08Z",
        traceId: "tr_1",
      }}
      trace={trace("ok", 8000)}
      notes={[
        { id: "n1", text: "Let me count them.", at: "2026-10-20T14:59:59Z" },
      ]}
    />,
  );
  const items = [...host.querySelectorAll(".thinking-step")];
  expect(items[0]?.textContent).toBe("Let me count them.");
  expect(items[1]?.classList.contains("note")).toBe(false);
  expect(host.querySelector("[data-agent-answer]")?.textContent).not.toContain(
    "Let me count",
  );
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
