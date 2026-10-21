import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ActiveTurn, AgentTurn } = await import("./TurnView");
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
  const answer = host.querySelector(".agent-answer");
  expect(answer?.textContent).toContain("All 6 recovery tests pass.");
  expect(answer?.closest('[data-slot="bubble"]')).toBeNull();
});
