import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { LearningPage } = await import("./LearningPage");
const { MemoryRouter, useLocation } = await import("react-router-dom");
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
  gateReason: "Guidance for Main reaches beyond one conversation",
  undoneAt: null,
};

type Sent = { method: string; path: string; body: unknown };

const skillProposal = {
  id: "skill-1",
  dreamId: "dream-1",
  skill: "handoff",
  baseHash: "123456789abcdeffedcba",
  candidate: "new content",
  diff: "-old handoff\n+include blockers",
  rationale: "Blockers were missing",
  evidence: ["observation-1"],
  observations: [
    {
      id: "observation-1",
      content: "The handoff missed blockers",
      provenance: "user",
      kind: "correction",
      evidence: { conversationId: "conversation-1" },
    },
  ],
  status: "proposed",
  createdAt: "2026-10-31T00:00:00Z",
  decidedAt: null,
};

function serve(sent: Sent[]) {
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    sent.push({
      method,
      path,
      body: init?.body ? JSON.parse(String(init.body)) : undefined,
    });
    if (path === "/api/dreams/pending-skill-reviews")
      return Response.json({ proposals: [] });
    if (path === "/api/dreams/skill-proposals") {
      return Response.json({
        proposals: [skillProposal],
        skippedObservations: [{ id: "skipped", content: "too long" }],
      });
    }
    if (path === "/api/dreams/journal")
      return Response.json({
        changes: [
          proposal,
          {
            ...proposal,
            id: "c-applied",
            status: "applied",
            text: "When handing off, list open questions.",
          },
        ],
        effects: {},
      });
    if (path === "/api/dreams/records")
      return Response.json({
        records: [
          {
            id: "r-1",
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
            text: "Trả lời tôi bằng tiếng Việt.",
            subject: "user",
            attribute: "response language",
            createdAt: "2026-10-31T00:00:00Z",
            updatedAt: "2026-10-31T00:00:00Z",
            delivered: true,
          },
        ],
        budgetChars: 2000,
      });
    if (path === "/api/dreams?limit=20") return Response.json({ runs: [] });
    return new Response("not found", { status: 404 });
  }) as typeof fetch;
}

async function flush() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

function Location() {
  const location = useLocation();
  return <output data-testid="location">{location.search}</output>;
}

async function render(route = "/learning") {
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={[route]}>
          <LearningPage />
          <Location />
        </MemoryRouter>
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

test("shows the global journal and pins without mutation controls", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  const text = document.body.textContent ?? "";
  expect(text).toContain("Proposed changes1");
  expect(text).toContain("New guidance");
  expect(text).toContain("When writing summaries, write them in English.");
  expect(text).toContain("Guidance for Main reaches beyond one conversation");
  expect(text).toContain("Applies to: Summarize the standup");
  expect(text).toContain("Trả lời tôi bằng tiếng Việt.");
  expect(text).toContain("response language");
  expect(text).toContain("When handing off, list open questions.");
  expect(text).toContain("Applied");
  expect(sent.some((item) => item.path === "/api/dreams/journal")).toBe(true);
  expect(text).toContain("No dreams recorded yet.");
  for (const name of ["Dream now", "Approve", "Reject", "Undo"])
    expect(button(name)).toBeUndefined();
  expect(sent.every((item) => item.method === "GET")).toBe(true);
});

test("observes scheduled dreams, including ones completed between reads", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  const { learningKeys } = await import("./api");
  await act(async () =>
    client.setQueryData(learningKeys.runs, {
      runs: [
        {
          id: "auto-1",
          status: "running",
          trigger: "schedule",
          startedAt: "2026-11-14T01:00:00Z",
          finishedAt: null,
          detail: null,
        },
      ],
    }),
  );
  await waitFor(() => document.body.textContent?.includes("running") ?? false);
  expect(document.body.textContent).toContain("Scheduled");
  const readsBefore = sent.filter(
    (item) => item.path === "/api/dreams/journal",
  ).length;
  await act(async () =>
    client.setQueryData(learningKeys.runs, {
      runs: [
        {
          id: "auto-2",
          status: "completed",
          trigger: "schedule",
          startedAt: "2026-11-15T01:00:00Z",
          finishedAt: "2026-11-15T01:02:00Z",
          detail: "Recorded two observations.",
        },
      ],
    }),
  );
  await waitFor(
    () =>
      sent.filter((item) => item.path === "/api/dreams/journal").length >
      readsBefore,
  );
  expect(document.body.textContent).toContain("Recorded two observations.");
  expect(document.body.textContent).toContain("completed");
  expect(sent.every((item) => item.method === "GET")).toBe(true);
});

async function waitFor(check: () => boolean) {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (check()) return;
    await act(async () => new Promise((resolve) => setTimeout(resolve, 10)));
  }
  throw new Error("Timed out waiting for the expected UI state");
}

test("reads proposal evidence and diff without decision controls", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  await waitFor(() => !!button("View details"));
  expect(document.body.textContent).toContain(
    "1 observation was not evaluated",
  );
  await act(async () => button("View details")!.click());
  await waitFor(() => !!document.querySelector('[role="dialog"]'));
  const text = document.body.textContent ?? "";
  expect(text).toContain("handoff proposal");
  expect(text).toContain("Read-only log");
  expect(text).toContain("Blockers were missing");
  expect(text).toContain("The handoff missed blockers");
  expect(text).toContain("User · Correction · Conversation");
  expect(text).toContain("Base version: 123456789abc");
  expect(text).toContain("-old handoff\n+include blockers");
  expect(text).toContain("Not evaluated");
  expect(button("Acknowledge")).toBeUndefined();
  expect(button("Dismiss")).toBeUndefined();
  expect(sent.every((item) => item.method === "GET")).toBe(true);
  expect(document.body.textContent).toContain("Trả lời tôi bằng tiếng Việt.");
});

test("a review link opens the requested proposal and closes cleanly", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render("/learning?proposal=skill-1");
  await waitFor(() => !!document.querySelector('[role="dialog"]'));
  expect(document.body.textContent).toContain("handoff proposal");
  expect(document.body.textContent).toContain("The handoff missed blockers");
  const close = button("Close");
  expect(close).not.toBeNull();
  await act(async () => close!.click());
  await waitFor(() => !document.querySelector('[role="dialog"]'));
  expect(
    document.querySelector('[data-testid="location"]')?.textContent,
  ).not.toContain("proposal=");
});

test("a review link to a missing proposal explains that it is unavailable", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render("/learning?proposal=deleted");
  await waitFor(
    () =>
      document.body.textContent?.includes(
        "This skill proposal is no longer available.",
      ) ?? false,
  );
  expect(button("View details")).toBeDefined();
  expect(button("Acknowledge")).toBeUndefined();
  expect(sent.filter((item) => item.method === "POST")).toHaveLength(0);
});
