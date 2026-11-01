import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { LearningPage } = await import("./LearningPage");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const originalFetch = globalThis.fetch;
let root: ReturnType<typeof createRoot>;
let client: InstanceType<typeof QueryClient>;
afterEach(async () => {
  await act(async () => root?.unmount());
  client?.clear();
  document.body.innerHTML = "";
  globalThis.fetch = originalFetch;
});
afterAll(() => GlobalRegistrator.unregister());

const proposal = {
  id: "c-1",
  dreamId: "d-1",
  scope: "global",
  operation: "add",
  recordId: "r-1",
  inputs: [],
  baseVersion: 0,
  text: "When writing summaries, write them in English.",
  detail: {
    comprehension: [
      { episode: "Summarize the standup", expected: true, applies: true },
    ],
  },
  evidence: [],
  status: "proposed",
  reason: null,
  createdAt: "2026-10-31T00:00:00Z",
  decidedAt: null,
  gate: "approval",
  gateReason: "Guidance for Main reaches beyond one Project",
  undoneAt: null,
};

type Sent = { method: string; path: string; body: unknown };

function serve(sent: Sent[]) {
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    sent.push({
      method,
      path,
      body: init?.body ? JSON.parse(String(init.body)) : undefined,
    });
    if (path.startsWith("/api/dreams/journal?"))
      return Response.json({ changes: [proposal], effects: {} });
    if (path.startsWith("/api/dreams/records?"))
      return Response.json({
        records: [
          {
            id: "r-1",
            scope: "global",
            kind: "guidance",
            text: proposal.text,
            status: "proposed",
            version: 0,
          },
        ],
      });
    if (path === "/api/pinned-instructions")
      return Response.json({
        pins: [
          {
            id: "p-1",
            projectId: null,
            text: "Trả lời tôi bằng tiếng Việt.",
            subject: "user",
            attribute: "response language",
            createdAt: "2026-10-31T00:00:00Z",
            updatedAt: "2026-10-31T00:00:00Z",
            delivered: true,
            crowdedOutIn: [],
          },
        ],
        budgetChars: 2000,
      });
    if (path === "/api/projects") return Response.json({ items: [] });
    if (path.startsWith("/api/dreams?")) return Response.json({ runs: [] });
    if (method === "POST" && path === "/api/dreams")
      return Response.json(
        { run: { id: "d-2", status: "running" } },
        { status: 202 },
      );
    if (method === "POST" && path.endsWith("/approve"))
      return Response.json({ ...proposal, status: "approved" });
    return new Response("not found", { status: 404 });
  }) as typeof fetch;
}

async function flush() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

async function render() {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <LearningPage />
      </QueryClientProvider>,
    ),
  );
  await flush();
}

function button(name: string) {
  return [...document.querySelectorAll("button")].find(
    (item) => item.textContent === name,
  );
}

test("shows the global proposals and pins, and approves against the proposed version", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  const text = document.body.textContent ?? "";
  expect(text).toContain("Proposed changes1");
  expect(text).toContain("New guidance");
  expect(text).toContain("When writing summaries, write them in English.");
  expect(text).toContain("Guidance for Main reaches beyond one Project");
  expect(text).toContain("Applies to: Summarize the standup");
  expect(text).toContain("Trả lời tôi bằng tiếng Việt.");
  expect(text).toContain("Everywhere · response language");
  expect(
    sent.some((item) => item.path === "/api/dreams/journal?scope=global"),
  ).toBe(true);

  await act(async () => button("Approve")!.click());
  await flush();
  expect(
    sent.find((item) => item.path === "/api/dreams/journal/c-1/approve"),
  ).toEqual({
    method: "POST",
    path: "/api/dreams/journal/c-1/approve",
    body: { expectedVersion: 0 },
  });
});

test("Dream now starts a global dream", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  await act(async () => button("Dream now")!.click());
  await flush();
  expect(
    sent.find((item) => item.method === "POST" && item.path === "/api/dreams")
      ?.body,
  ).toEqual({ scope: "global" });
});
