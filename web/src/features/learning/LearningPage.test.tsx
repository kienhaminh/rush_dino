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

const skillProposal = {
  id: "skill-1",
  dreamId: "dream-1",
  scope: "global",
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

function serve(
  sent: Sent[],
  options: { stale?: boolean; projectProposal?: boolean } = {},
) {
  let status = "proposed";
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
    if (path.startsWith("/api/dreams/skill-proposals?")) {
      const project = path.includes("scope=project-1");
      return Response.json({
        proposals: project
          ? options.projectProposal
            ? [{ ...skillProposal, scope: "project-1", status }]
            : []
          : [{ ...skillProposal, status }],
        skippedObservations: project
          ? []
          : [{ id: "skipped", content: "too long" }],
      });
    }
    if (path === "/api/dreams/skill-proposals/skill-1/decision") {
      const decision = JSON.parse(String(init?.body)).decision;
      if (decision === "acknowledged" && options.stale)
        return Response.json(
          { error: "skill base changed since proposal" },
          { status: 409 },
        );
      status = decision;
      return Response.json({ ...skillProposal, status });
    }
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
          {
            id: "p-2",
            projectId: "project-1",
            text: "Project one instruction",
            subject: "user",
            attribute: "style",
            createdAt: "2026-10-31T00:00:00Z",
            updatedAt: "2026-10-31T00:00:00Z",
            delivered: true,
            crowdedOutIn: [],
          },
          {
            id: "p-3",
            projectId: "project-2",
            text: "Other project instruction",
            subject: "user",
            attribute: "style",
            createdAt: "2026-10-31T00:00:00Z",
            updatedAt: "2026-10-31T00:00:00Z",
            delivered: true,
            crowdedOutIn: [],
          },
        ],
        budgetChars: 2000,
      });
    if (path === "/api/projects")
      return Response.json({
        items: [{ id: "project-1", name: "Project One" }],
      });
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

async function waitFor(check: () => boolean) {
  for (let attempt = 0; attempt < 100; attempt++) {
    if (check()) return;
    await act(async () => new Promise((resolve) => setTimeout(resolve, 10)));
  }
  throw new Error("Timed out waiting for the expected UI state");
}

test("reviews evidence and diff, records acknowledgement, and changes scope", async () => {
  const sent: Sent[] = [];
  serve(sent);
  await render();
  await waitFor(() => !!button("Review"));
  expect(document.body.textContent).toContain(
    "1 observation was not evaluated",
  );
  await act(async () => button("Review")!.click());
  await waitFor(() => !!button("Acknowledge"));
  const text = document.body.textContent ?? "";
  expect(text).toContain("Review handoff proposal");
  expect(text).toContain("A decision does not apply changes to any file");
  expect(text).toContain("Blockers were missing");
  expect(text).toContain("The handoff missed blockers");
  expect(text).toContain("User · Correction · Conversation");
  expect(text).toContain("Base version: 123456789abc");
  expect(text).toContain("-old handoff\n+include blockers");
  expect(text).toContain("Not evaluated");
  await act(async () => button("Acknowledge")!.click());
  await waitFor(
    () => document.body.textContent?.includes("Acknowledged") ?? false,
  );
  expect(sent.find((item) => item.path.endsWith("/skill-1/decision"))).toEqual({
    method: "POST",
    path: "/api/dreams/skill-proposals/skill-1/decision",
    body: { decision: "acknowledged" },
  });
  const scope = document.querySelector<HTMLSelectElement>(
    'select[aria-label="Learning scope"]',
  )!;
  await act(async () => {
    scope.value = "project-1";
    scope.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await waitFor(
    () =>
      document.body.textContent?.includes(
        "No skill proposals for this scope",
      ) ?? false,
  );
  expect(
    sent.some(
      (item) => item.path === "/api/dreams/skill-proposals?scope=project-1",
    ),
  ).toBe(true);
  expect(document.body.textContent).not.toContain("Blockers were missing");
  expect(document.body.textContent).toContain("Trả lời tôi bằng tiếng Việt.");
  expect(document.body.textContent).toContain("Project one instruction");
  expect(document.body.textContent).not.toContain("Other project instruction");
});

test("a stale skill proposal cannot be acknowledged but can be dismissed", async () => {
  const sent: Sent[] = [];
  serve(sent, { stale: true });
  await render();
  await waitFor(() => !!button("Review"));
  await act(async () => button("Review")!.click());
  await waitFor(() => !!button("Acknowledge"));
  await act(async () => button("Acknowledge")!.click());
  await waitFor(() => !!document.querySelector('[role="alert"]'));
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    "changed since it was created",
  );
  expect(button("Acknowledge")?.disabled).toBe(true);
  expect(button("Dismiss")?.disabled).toBe(false);
  await act(async () => button("Dismiss")!.click());
  await waitFor(
    () => document.body.textContent?.includes("Dismissed") ?? false,
  );
  expect(
    sent
      .filter((item) => item.path.endsWith("/skill-1/decision"))
      .map((item) => item.body),
  ).toEqual([{ decision: "acknowledged" }, { decision: "dismissed" }]);
});

test("a scoped review link opens the requested proposal and closes cleanly", async () => {
  const sent: Sent[] = [];
  serve(sent, { projectProposal: true });
  await render("/learning?scope=project-1&proposal=skill-1");
  await waitFor(() => !!button("Acknowledge"));
  expect(
    document.querySelector<HTMLSelectElement>(
      'select[aria-label="Learning scope"]',
    )?.value,
  ).toBe("project-1");
  expect(
    sent.some(
      (item) => item.path === "/api/dreams/skill-proposals?scope=project-1",
    ),
  ).toBe(true);
  expect(document.body.textContent).toContain("Review handoff proposal");
  expect(document.body.textContent).toContain("The handoff missed blockers");
  const close = button("Close");
  expect(close).not.toBeNull();
  await act(async () => close!.click());
  await waitFor(() => !button("Acknowledge"));
  expect(
    document.querySelector('[data-testid="location"]')?.textContent,
  ).not.toContain("proposal=");
  expect(
    document.querySelector('[data-testid="location"]')?.textContent,
  ).toContain("scope=project-1");
});

test("a review link to a missing proposal explains that it is unavailable", async () => {
  const sent: Sent[] = [];
  serve(sent, { projectProposal: true });
  await render("/learning?scope=project-1&proposal=deleted");
  await waitFor(
    () =>
      document.body.textContent?.includes(
        "This skill proposal is no longer available in this scope.",
      ) ?? false,
  );
  expect(
    document.querySelector<HTMLSelectElement>(
      'select[aria-label="Learning scope"]',
    )?.value,
  ).toBe("project-1");
  expect(button("Review")).toBeDefined();
  expect(button("Acknowledge")).toBeUndefined();
  expect(sent.filter((item) => item.method === "POST")).toHaveLength(0);
});
