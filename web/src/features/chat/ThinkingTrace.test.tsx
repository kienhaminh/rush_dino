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

test("turns each tool into a step, and leaves the reply's panels to the answer", async () => {
  const root = span("root", "request", "Why is it slow?", "running");
  const spans = [
    root,
    span("s1", "tool_call", "web_search", "ok", { query: "tokio latency" }),
    span("s2", "tool_call", "web_search", "ok", { query: "reqwest pool" }),
    span("s3", "tool_call", "web_fetch", "ok", {
      url: "https://www.docs.rs/reqwest",
    }),
    span("s4", "tool_call", "grep", "ok", { pattern: "pool_idle_timeout" }),
    span("s5", "tool_call", "edit", "ok", {
      path: "docs/recovery-guide.md",
      oldText: "Replay the journal.",
      newText: "Take the journal lock.\nReplay the journal.\nRelease the lock.",
    }),
    span("s6", "tool_call", "image", "ok", {
      prompt: "Diagram of the journal lock",
      filename: "journal-lock",
    }),
    span("s7", "tool_call", "message", "ok", {
      title: "Latency, 14 days",
      blocks: [{ type: "openui" }],
    }),
    span("s8", "tool_call", "github__create_pull_request", "running", {
      title: "Document the journal lock",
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
    "Fetched 1 page",
    "Searched the code",
    "Edited 1 file",
    "Created an image",
    "Calling GitHub",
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
  expect(steps[3]!.querySelector(".thinking-source")?.textContent).toBe(
    "recovery-guide.md +3 −1",
  );
  expect(steps[4]!.querySelector("q.thinking-detail")?.textContent).toBe(
    "Diagram of the journal lock",
  );
  expect(steps[4]!.querySelector(".thinking-source")?.textContent).toBe(
    "journal-lock.png",
  );
  expect(steps[5]!.classList.contains("running")).toBe(true);
  expect(steps[5]!.querySelector("code.thinking-detail")?.textContent).toBe(
    "create_pull_request",
  );
  expect(host.querySelector(".thinking-header")?.textContent).toContain("4s");

  await act(async () => view.unmount());
});
