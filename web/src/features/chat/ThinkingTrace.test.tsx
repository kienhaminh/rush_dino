import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { ThinkingTrace } = await import("./ThinkingTrace");
type Span = import("./MessageTrace").Span;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const start = Date.parse("2026-10-20T15:00:00Z");

function span(
  id: string,
  kind: string,
  name: string,
  status: string,
  input: Record<string, unknown> | null = null,
): Span {
  return {
    spanId: id,
    parentSpanId: id === "root" ? null : "root",
    kind,
    name,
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
    durationMs: status === "running" ? null : 1000,
    promptTokens: null,
    completionTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    costMicroUsd: null,
    startedAt: new Date(
      start + Number(id.replace(/\D/g, "") || 0),
    ).toISOString(),
    endedAt: null,
    inputExcerpt: input && JSON.stringify(input),
    outputExcerpt: null,
    attributes: null,
  };
}

test("turns each tool into a step and groups searches and page reads", async () => {
  const root = span("root", "request", "Why is it slow?", "running");
  const spans = [
    root,
    span("s1", "tool_call", "web_search", "ok", { query: "tokio latency" }),
    span("s2", "tool_call", "web_search", "ok", { query: "reqwest pool" }),
    span("s3", "tool_call", "web_fetch", "ok", {
      url: "https://www.docs.rs/reqwest",
    }),
    span("s4", "tool_call", "grep", "ok", { pattern: "pool_idle_timeout" }),
    span("s5", "tool_call", "message", "running", {
      title: "Latency, 14 days",
      blocks: [{ type: "openui" }],
    }),
  ];
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <ThinkingTrace
        trace={{
          traceId: "tr_1",
          root: { span: root, children: [] },
          spans,
        }}
        now={start + 4000}
      />,
    ),
  );

  const steps = [...host.querySelectorAll(".thinking-step")];
  expect(
    steps.map((step) => step.querySelector(".thinking-label")?.textContent),
  ).toEqual([
    "Searched the web 2 times",
    "Read 1 page",
    "Searched the code",
    "Visualizing",
  ]);
  expect(
    [...steps[0]!.querySelectorAll(".thinking-source")].map(
      (chip) => chip.textContent,
    ),
  ).toEqual(["tokio latency", "reqwest pool"]);
  expect(steps[1]!.querySelector(".thinking-source")?.textContent).toBe(
    "docs.rs",
  );
  expect(steps[2]!.querySelector("code.thinking-detail")?.textContent).toBe(
    "pool_idle_timeout",
  );
  expect(steps[3]!.classList.contains("running")).toBe(true);
  expect(steps[3]!.querySelectorAll(".thinking-chart i")).toHaveLength(6);
  expect(host.querySelector(".thinking-header")?.textContent).toContain("4s");

  await act(async () => view.unmount());
});
