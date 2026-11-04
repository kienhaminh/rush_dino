import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { AutomationEditor } = await import("./AutomationEditor");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: { root: ReturnType<typeof createRoot>; host: HTMLElement }[] =
  [];
afterEach(async () => {
  for (const { root, host } of mounted.splice(0)) {
    await act(async () => root.unmount());
    host.remove();
  }
});

async function render() {
  const posts: unknown[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (init?.method === "POST" && path === "/api/cron") {
      posts.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify({ id: "cron_1" }), { status: 200 });
    }
    const body =
      path === "/api/projects"
        ? { items: [{ id: "p1", name: "Workspace", path: "/work" }] }
        : path === "/api/processes"
          ? {
              items: [
                {
                  id: "wf_approved",
                  name: "Review workflow",
                  enabled: true,
                  mode: "adaptive",
                  reviewState: "approved",
                },
                {
                  id: "wf_draft",
                  name: "Draft workflow",
                  enabled: true,
                  mode: "adaptive",
                  reviewState: "draft",
                },
              ],
            }
          : { items: [] };
    return new Response(JSON.stringify(body), { status: 200 });
  }) as typeof fetch;
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  mounted.push({ root, host });
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <AutomationEditor onClose={() => {}} />
      </QueryClientProvider>,
    ),
  );
  return { posts };
}

async function fill(selector: string, value: string) {
  const input = document.querySelector<HTMLInputElement | HTMLTextAreaElement>(
    selector,
  );
  expect(input).not.toBeNull();
  const prototype =
    input instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  await act(async () => {
    Object.getOwnPropertyDescriptor(prototype, "value")!.set!.call(
      input,
      value,
    );
    input!.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function createButton() {
  const button = [
    ...document.querySelectorAll<HTMLButtonElement>("button"),
  ].find((item) => item.textContent === "Create automation");
  expect(button).toBeDefined();
  return button!;
}

async function waitFor(selector: string) {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    const element = document.querySelector<HTMLElement>(selector);
    if (element) return element;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error(`Missing ${selector}`);
}

async function choose(label: string, option: string) {
  const trigger = await waitFor(`[aria-label="${label}"]`);
  await act(async () => trigger.click());
  const item = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((element) => element.textContent === option);
  expect(item).toBeDefined();
  await act(async () => item!.click());
}

test("creates an agent turn on the default schedule", async () => {
  const { posts } = await render();
  expect(createButton().disabled).toBe(true);
  await fill("#automation-name", " Daily digest ");
  await fill("#automation-message", " Summarize changes ");
  expect(createButton().disabled).toBe(false);
  await act(async () => createButton().click());
  expect(posts).toHaveLength(1);
  expect(posts[0]).toMatchObject({
    name: "Daily digest",
    schedule: { kind: "cron", expr: "0 9 * * *" },
    target: { kind: "agent_turn", message: "Summarize changes" },
  });
});

test("creates a scheduled task only with a project, approved workflow and complete task", async () => {
  const { posts } = await render();
  await fill("#automation-name", "Weekly review");
  await choose("Action", "Task");
  await fill("#automation-task-title", " Review report ");
  await fill("#automation-task-request", " Check changes ");
  await fill(
    "#automation-task-criteria",
    " Errors identified \n\n Summary written ",
  );
  expect(createButton().disabled).toBe(true);
  await choose("Project", "Workspace");
  expect(createButton().disabled).toBe(true);
  const workflow = await waitFor('[aria-label="Workflow"]');
  await act(async () => workflow.click());
  const options = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ];
  expect(options.map((item) => item.textContent)).toContain("Review workflow");
  expect(options.map((item) => item.textContent)).not.toContain(
    "Draft workflow",
  );
  await act(async () =>
    options.find((item) => item.textContent === "Review workflow")!.click(),
  );
  await fill("#automation-task-criteria", " \n ");
  expect(createButton().disabled).toBe(true);
  expect(posts).toHaveLength(0);
  await fill(
    "#automation-task-criteria",
    " Errors identified \n\n Summary written ",
  );
  expect(createButton().disabled).toBe(false);
  await act(async () => createButton().click());
  expect(posts).toHaveLength(1);
  expect(posts[0]).toMatchObject({
    name: "Weekly review",
    schedule: { kind: "cron", expr: "0 9 * * *" },
    target: {
      kind: "task",
      project_id: "p1",
      workflow_id: "wf_approved",
      title: "Review report",
      request: "Check changes",
      criteria: ["Errors identified", "Summary written"],
    },
  });
});
