import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { QuestionCard, QuestionForm } = await import("./QuestionForm");
const { chatApi } = await import("@/features/chat/api");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("approval displays the complete action and handles decisions and retry", async () => {
  const command = `echo ${"x".repeat(700)} END-OF-COMMAND`;
  const summary = '<img src=x onerror="alert(1)">';
  const request = {
    requestId: "approval",
    payload: {
      spec: { title: "Mira needs your approval", fields: [] },
      approval: { command, cwd: "/work/app", summary },
    },
  };
  const answers: Record<string, unknown>[] = [];
  let cancellations = 0;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = (pending: boolean, error: unknown = null) =>
    root.render(
      <QuestionCard
        request={request}
        pending={pending}
        error={error}
        onSubmit={(values) => answers.push(values)}
        onCancel={() => cancellations++}
      />,
    );
  const button = (label: string) =>
    [...host.querySelectorAll("button")].find(
      (item) => item.textContent === label,
    )!;
  try {
    await act(async () => render(false));
    expect(host.textContent).toContain(command);
    expect(host.textContent).toContain("Mira needs your approval");
    expect(host.textContent).toContain("/work/app");
    expect(host.textContent).toContain(summary);
    expect(host.querySelector("img")).toBeNull();
    await act(async () => button("Allow").click());
    expect(answers).toEqual([{ decision: "allow" }]);
    await act(async () => button("Allow for this session").click());
    expect(answers).toEqual([
      { decision: "allow" },
      { decision: "allow_session" },
    ]);
    await act(async () => button("Deny").click());
    expect(cancellations).toBe(1);
    await act(async () => render(true));
    expect(button("Allow").disabled).toBe(true);
    expect(button("Allow for this session").disabled).toBe(true);
    expect(button("Deny").disabled).toBe(true);
    await act(async () => render(false, new Error("Could not save")));
    expect(host.textContent).toContain("Could not save");
    await act(async () => button("Allow").click());
    expect(answers).toEqual([
      { decision: "allow" },
      { decision: "allow_session" },
      { decision: "allow" },
    ]);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

test("a request without approval metadata remains an ordinary question", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QuestionCard
          request={{
            requestId: "question",
            payload: { spec: { title: "What next?", fields: [] } },
          }}
          pending={false}
          error={null}
          onSubmit={() => {}}
          onCancel={() => {}}
        />,
      ),
    );
    expect(host.textContent).toContain("What next?");
    expect(host.textContent).toContain("Submit");
    expect(host.textContent).not.toContain("Approval needed");
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

test("an approval with unavailable action details can only be denied", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  let cancellations = 0;
  try {
    await act(async () =>
      root.render(
        <QuestionCard
          request={{
            requestId: "approval",
            payload: {
              spec: { title: "Approval needed", fields: [] },
              approval: {
                command: " ",
                cwd: "",
                summary: "Details unavailable",
              },
            },
          }}
          pending={false}
          error={null}
          onSubmit={() => {
            throw new Error("Must not allow");
          }}
          onCancel={() => cancellations++}
        />,
      ),
    );
    const buttons = [...host.querySelectorAll("button")];
    const allow = buttons.find((button) => button.textContent === "Allow")!;
    const deny = buttons.find((button) => button.textContent === "Deny")!;
    expect(allow.disabled).toBe(true);
    expect(deny.disabled).toBe(false);
    expect(host.textContent).toContain("Action details are unavailable");
    await act(async () => deny.click());
    expect(cancellations).toBe(1);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

test("only approval allow sends the full displayed command", async () => {
  const command = `printf ${"x".repeat(700)} END`;
  const original = chatApi.answer;
  const calls: unknown[][] = [];
  chatApi.answer = async (...args) => {
    calls.push(args);
    return undefined;
  };
  const client = new QueryClient({
    defaultOptions: { mutations: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const spec = { title: "Question", fields: [] };
  const render = (approval: boolean) =>
    root.render(
      <QueryClientProvider client={client}>
        <QuestionForm
          request={{
            requestId: "request",
            payload: {
              spec,
              ...(approval && { approval: { command, cwd: "/work" } }),
            },
          }}
        />
      </QueryClientProvider>,
    );
  const click = async (label: string) => {
    const button = [...host.querySelectorAll("button")].find(
      (item) => item.textContent === label,
    )!;
    await act(async () => {
      button.click();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  };
  try {
    await act(async () => render(true));
    await click("Allow");
    expect(calls[0]).toEqual(["request", { decision: "allow" }, command]);
    await click("Allow for this session");
    expect(calls[1]).toEqual([
      "request",
      { decision: "allow_session" },
      command,
    ]);
    await click("Deny");
    expect(calls[2]).toEqual(["request", undefined, undefined]);
    await act(async () => render(false));
    await click("Submit");
    expect(calls[3]).toEqual(["request", {}, undefined]);
  } finally {
    chatApi.answer = original;
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("answer includes the displayed command in the submitted request body", async () => {
  const original = globalThis.fetch;
  const bodies: unknown[] = [];
  globalThis.fetch = (async (_input, init) => {
    bodies.push(JSON.parse(String(init?.body)));
    return new Response("{}", { status: 200 });
  }) as typeof fetch;
  try {
    await chatApi.answer("id", { decision: "allow" }, "echo full command");
    await chatApi.answer("id");
    expect(bodies).toEqual([
      {
        status: "submitted",
        values: { decision: "allow" },
        displayedCommand: "echo full command",
      },
      { status: "cancelled" },
    ]);
  } finally {
    globalThis.fetch = original;
  }
});
