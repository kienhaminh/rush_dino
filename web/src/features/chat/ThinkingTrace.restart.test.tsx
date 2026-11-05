import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { ThinkingTrace } = await import("./ThinkingTrace");
type Span = import("./MessageTrace").Span;
type Trace = import("./MessageTrace").Trace;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const start = "2026-11-05T10:00:00.000Z";

function span(partial: Partial<Span> & Pick<Span, "spanId" | "kind" | "name" | "status">): Span {
  return {
    parentSpanId: partial.spanId === "root" ? null : "root",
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
    durationMs: null,
    promptTokens: null,
    completionTokens: null,
    cacheReadTokens: null,
    cacheWriteTokens: null,
    costMicroUsd: null,
    startedAt: start,
    endedAt: null,
    inputExcerpt: null,
    outputExcerpt: null,
    attributes: null,
    ...partial,
  };
}

function traceOf(shell: Span): Trace {
  const root = span({
    spanId: "root",
    kind: "request",
    name: "request",
    status: "running",
  });
  return { traceId: "tr", root: { span: root, children: [] }, spans: [root, shell] };
}

async function textOf(trace: Trace): Promise<string> {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(<ThinkingTrace trace={trace} now={Date.parse(start) + 1000} />);
  });
  const text = host.textContent ?? "";
  await act(async () => root.unmount());
  host.remove();
  return text;
}

test("a shell in flight at restart is unknown and not Continuing", async () => {
  const text = await textOf(
    traceOf(
      span({
        spanId: "shell",
        kind: "delegation",
        name: "Stego",
        status: "running",
        outputExcerpt:
          "This shell was in flight when RushDino stopped. It was not run again. Check whether it finished.\n\n`echo once`",
      }),
    ),
  );
  expect(text).toContain("Interrupted · Outcome unknown");
  expect(text).not.toContain("Continuing");
});

test("a resumed teammate with no shell interruption can say Continuing", async () => {
  const text = await textOf(
    traceOf(
      span({
        spanId: "child",
        kind: "delegation",
        name: "Parasaur",
        status: "running",
        attributes: { resumed: true },
      }),
    ),
  );
  expect(text).toContain("Continuing");
  expect(text).not.toContain("Interrupted · Outcome unknown");
});
