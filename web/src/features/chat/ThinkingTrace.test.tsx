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
    span("s5b", "tool_call", "edit", "ok", {
      path: "src/journal.rs",
      edits: [
        { oldText: "lock()", newText: "lock()?;\nreplay()" },
        { oldText: "TODO", newText: "done" },
      ],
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
    "Edited 2 files",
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
  expect(
    [...steps[3]!.querySelectorAll(".thinking-source")].map(
      (chip) => chip.textContent,
    ),
  ).toEqual(["recovery-guide.md +3 −1", "journal.rs +3 −2"]);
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

test("shows each teammate Dino asks, what it is doing and how it ended", async () => {
  const root = span("root", "request", "Prepare the release", "running");
  const under = (child: Span, parent: string) => ({
    ...child,
    parentSpanId: parent,
  });
  const ask = (id: string, agent: string, status: string, task: string) => [
    span(id, "tool_call", "delegate", status, { agent_name: agent, task }),
    under(span(`${id}0`, "delegation", agent, status), id),
  ];
  const spans = [
    root,
    // Working: its current step shows in its status.
    ...ask("s1", "pocket-rex", "running", "Check whether main is green."),
    under(
      span("s11", "tool_call", "read", "ok", { path: "report.xml" }),
      "s10",
    ),
    under(
      span("s12", "tool_call", "bash", "running", { command: "cargo test" }),
      "s10",
    ),
    // Waiting: it asked you something and stopped there.
    ...ask("s2", "steggy", "running", "Draft the release notes."),
    under(span("s21", "tool_call", "request_user_input", "running"), "s20"),
    // Failed: the reason it stopped.
    ...ask("s3", "trici", "error", "Tag the release."),
    span("s4", "tool_call", "agent_inbox", "ok", {
      action: "send",
      to: "steggy",
      content: "Use the 0.9.3 changelog.",
    }),
  ];
  spans[spans.length - 2] = {
    ...spans[spans.length - 2]!,
    outputExcerpt: "No permission to push tags",
  };
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <ThinkingTrace
        trace={{ traceId: "tr_2", root: { span: root, children: [] }, spans }}
        now={start + 5000}
      />,
    ),
  );

  const labels = [...host.querySelectorAll(".thinking-label")].map(
    (label) => label.textContent,
  );
  expect(labels).toEqual([
    "Asking pocket-rex",
    "Asking steggy",
    "trici couldn't finish",
    // The last chip step stays live until the run moves on.
    "Messaging a teammate",
  ]);
  const teams = [...host.querySelectorAll(".thinking-team")];
  expect(teams.map((team) => team.className.split(" ")[1])).toEqual([
    "working",
    "waiting",
    "failed",
  ]);
  expect(
    teams.map(
      (team) => team.querySelector(".thinking-team-status")?.textContent,
    ),
  ).toEqual([
    "Working · Running",
    "Waiting for your answer",
    "Failed · No permission to push tags",
  ]);
  // While it works, its own steps show under its name.
  expect(
    [...teams[0]!.querySelectorAll(".thinking-team-steps li")].map(
      (step) => step.textContent,
    ),
  ).toEqual(["Read 1 filereport.xml", "Runningcargo test"]);

  await act(async () => view.unmount());
});

test("shows a teammate from its delegation span, which the server records beside the delegate call", async () => {
  const root = span("root", "request", "Review and plan", "running");
  const asked = (id: string, agent: string, status: string, task: string) => ({
    ...span(id, "delegation", agent, status),
    inputExcerpt: task,
  });
  const spans = [
    root,
    asked("s1", "triceratops", "ok", "Review workflow.rs."),
    {
      ...span("s11", "tool_call", "read", "ok", { path: "workflow.rs" }),
      parentSpanId: "s1",
    },
    asked("s2", "bronto", "running", "Rank the tech debt."),
    {
      ...span("s21", "tool_call", "grep", "running", { pattern: "Risk" }),
      parentSpanId: "s2",
    },
    // The finished call is written after its delegation, with no duration of its own.
    span("s3", "tool_call", "delegate", "ok", {
      agent_name: "triceratops",
      task: "Review workflow.rs.",
    }),
  ];
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <ThinkingTrace
        trace={{ traceId: "tr_3", root: { span: root, children: [] }, spans }}
        now={start + 5000}
      />,
    ),
  );

  const steps = [...host.querySelectorAll(".thinking-step")];
  expect(
    steps.map((step) => step.querySelector(".thinking-label")?.textContent),
  ).toEqual(["triceratops finished", "Asking bronto"]);
  expect(steps[1]!.querySelector(".thinking-detail")?.textContent).toBe(
    "Rank the tech debt.",
  );
  const teams = [...host.querySelectorAll(".thinking-team")];
  expect(teams.map((team) => team.className.split(" ")[1])).toEqual([
    "done",
    "working",
  ]);
  expect(teams[1]!.querySelector(".thinking-team-status")?.textContent).toBe(
    "Working · Searching the code",
  );

  await act(async () => view.unmount());
});

test("distinguishes schedule actions, unknown input, and failed calls", async () => {
  const root = span("root", "request", "Schedules", "running");
  const actions = [
    "create",
    "update",
    "delete",
    "get",
    "pause",
    "resume",
    "run_now",
    "future_action",
  ];
  const spans = [
    root,
    ...actions.map((action, index) =>
      span(`s${index + 1}`, "tool_call", "cron_manage", "ok", { action }),
    ),
    span("s9", "tool_call", "cron_manage", "error", { action: "delete" }),
    {
      ...span("s10", "tool_call", "cron_manage", "ok"),
      inputExcerpt: "{truncated",
    },
    span("s11", "tool_call", "skill_search", "ok", { query: "slides" }),
    span("s12", "tool_call", "read", "error", { path: "missing.md" }),
    span("s13", "tool_call", "read", "ok", { path: "README.md" }),
    span("s14", "tool_call", "workflow", "ok", { action: "create" }),
    span("s15", "tool_call", "workflow", "ok", { action: "list" }),
    span("s16", "tool_call", "project", "ok", { action: "remove" }),
    span("s17", "tool_call", "unknown_tool", "error"),
  ];
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <ThinkingTrace
        trace={{
          traceId: "actions",
          root: { span: root, children: [] },
          spans,
        }}
        now={start + 10000}
      />,
    ),
  );
  const steps = [...host.querySelectorAll(".thinking-step")];
  expect(
    steps.map((step) => step.querySelector(".thinking-label")?.textContent),
  ).toEqual([
    "Created a schedule",
    "Updated a schedule",
    "Deleted a schedule",
    "Checked a schedule",
    "Paused a schedule",
    "Resumed a schedule",
    "Triggered a schedule",
    "Used schedule tool",
    "Failed: Deleting a schedule",
    "Used schedule tool",
    "Searched skills",
    "Failed: Reading",
    "Created a workflow",
    "Listed workflows",
    "Deleted a project",
    "Failed: Using unknown_tool",
  ]);
  expect(
    new Set(
      steps.slice(0, 3).map((step) => step.querySelector("svg")?.innerHTML),
    ).size,
  ).toBe(3);
  expect(
    steps[10]?.querySelector("svg")?.classList.contains("lucide-book-open"),
  ).toBe(true);
  expect(
    steps[11]?.querySelector("svg")?.classList.contains("lucide-file-text"),
  ).toBe(true);
  await act(async () => view.unmount());
});

test("hides completed answer-only traces but keeps activity, actions, and failures", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  const render = async (status: string, children: Span[], thoughts = false) => {
    const root = span("root", "request", "Hello", status);
    await act(async () =>
      view.render(
        <ThinkingTrace
          trace={{
            traceId: "simple",
            root: { span: root, children: [] },
            spans: [root, ...children],
          }}
          thoughts={thoughts}
          now={start + 4000}
        />,
      ),
    );
  };
  const answerOnly = [
    span("s1", "llm_call", "model", "ok"),
    span("s2", "tool_call", "message", "ok"),
  ];
  await render("running", answerOnly);
  expect(host.querySelector(".thinking-header")?.textContent).toContain(
    "Working",
  );
  await render("ok", answerOnly);
  expect(host.querySelector(".thinking-trace")).toBeNull();
  await render("ok", answerOnly, true);
  expect(host.querySelector(".thinking-trace")).not.toBeNull();
  await render("ok", [
    ...answerOnly,
    span("s3", "tool_call", "read", "ok", { path: "README.md" }),
  ]);
  expect(host.querySelector(".thinking-header")?.textContent).toContain(
    "Worked for 1s",
  );
  await render("ok", [span("s1", "delegation", "reviewer", "ok")]);
  expect(host.querySelector(".thinking-trace")).not.toBeNull();
  await render("error", answerOnly);
  expect(host.querySelector(".thinking-header")?.textContent).toContain(
    "Stopped after 1s",
  );
  await render("cancelled", answerOnly);
  expect(host.querySelector(".thinking-header")?.textContent).toContain(
    "Stopped after 1s",
  );
  await act(async () => view.unmount());
});

test("formats running and finished elapsed time in seconds, minutes and hours", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  for (const [ms, label] of [
    [59999, "59s"],
    [60000, "1m 0s"],
    [3599999, "59m 59s"],
    [3600000, "1h 0m 0s"],
    [7682000, "2h 8m 2s"],
  ] as const) {
    for (const status of ["running", "ok", "cancelled"]) {
      const root = {
        ...span("root", "request", "Long task", status),
        durationMs: status === "running" ? null : ms,
      };
      await act(async () =>
        view.render(
          <ThinkingTrace
            trace={{
              traceId: "elapsed",
              root: { span: root, children: [] },
              spans: [root],
            }}
            thoughts
            now={start + ms}
          />,
        ),
      );
      const header = host.querySelector(".thinking-header");
      expect(
        status === "running"
          ? header?.querySelector(".thinking-timer")?.textContent
          : header?.textContent,
      ).toContain(label);
    }
  }
  await act(async () => view.unmount());
  host.remove();
});
