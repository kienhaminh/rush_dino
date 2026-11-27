import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { ResearchSpacePage } = await import("./ResearchSpacePage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 40 && !check(); i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
  }
}

function setValue(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

const project = {
  id: "p1",
  name: "Oversight",
  path: "/work/oversight",
  defaultBranch: "main",
  primaryMetric: "success",
  experimentCount: 2,
  liveRunCount: 1,
  paperCount: 1,
  createdAt: "2026-11-28T10:00:00Z",
  updatedAt: "2026-11-28T10:00:00Z",
};

function experiment(
  id: string,
  title: string,
  parentId: string | null,
  extra: Record<string, unknown>,
) {
  return {
    id,
    projectId: "p1",
    parentId,
    title,
    hypothesis: "",
    command: "",
    baseBranch: parentId ? "orx/baseline" : "main",
    branchName: `orx/${id}`,
    conversationId: `conv-${id}`,
    missionId: `research-${id}`,
    status: "done",
    summary: "",
    metrics: {},
    runCount: 1,
    createdAt: "2026-11-28T10:00:00Z",
    updatedAt: "2026-11-28T10:00:00Z",
    ...extra,
  };
}

const baseline = experiment("baseline", "Baseline · no oversight", null, {
  status: "frozen",
  metrics: { success: 58, questions: 0 },
});
const askFirst = experiment(
  "ask-first",
  "Ask before irreversible steps",
  "baseline",
  {
    status: "running",
    hypothesis: "Asking first keeps success 10+ points above the baseline.",
    command: "uv run eval.py --policy ask-first",
    metrics: { success: 75.1, questions: 1.8 },
    updatedAt: "2026-11-28T11:00:00Z",
  },
);
const liveRun = {
  id: "run-1",
  experimentId: "ask-first",
  label: "r-0412",
  backend: "modal",
  status: "running",
  sessionsDone: 26,
  sessionsTotal: 40,
  metrics: { success: 75.1 },
  series: [60, 66, 70, 75.1],
  createdAt: "2026-11-28T11:00:00Z",
  updatedAt: "2026-11-28T11:00:00Z",
};

test("ResearchSpacePage shows the experiment tree, inspector and comparison, and messages the team", async () => {
  const originalFetch = globalThis.fetch;
  const calls: { url: string; method: string; body?: string }[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({
      url,
      method,
      body: typeof init?.body === "string" ? init.body : undefined,
    });
    if (url === "/api/spaces") {
      return Response.json([
        {
          id: "research",
          description: "Research",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        },
      ]);
    }
    if (url === "/api/spaces/research/projects") {
      return Response.json({ items: [project] });
    }
    if (url === "/api/spaces/research/projects/p1") {
      return Response.json({
        project,
        experiments: [baseline, askFirst],
        runs: [liveRun],
        papers: [],
      });
    }
    if (url === "/api/spaces/research/experiments/ask-first") {
      return Response.json({
        experiment: askFirst,
        project,
        parent: baseline,
        runs: [liveRun],
        papers: [
          {
            id: "paper-1",
            projectId: "p1",
            experimentId: "ask-first",
            title: "Agents that learn from feedback",
            source: "arXiv 2026",
            url: "https://arxiv.org/abs/1",
            quote: "Ask before acting.",
            createdAt: "2026-11-28T11:00:00Z",
          },
        ],
        teamMessages: [],
      });
    }
    if (url.endsWith("/messages") && method === "POST") {
      return Response.json({ experiment: askFirst, run: { id: "r" } });
    }
    if (url.startsWith("/api/conversations/conv-ask-first/updates")) {
      return Response.json({ kind: "snapshot", messages: [], cursor: "1" });
    }
    if (url === "/api/agents") return Response.json({ items: [] });
    return Response.json({});
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/spaces/research"]}>
            <Routes>
              <Route path="/spaces/research" element={<ResearchSpacePage />} />
              <Route
                path="/spaces/research/:experimentId"
                element={<ResearchSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await waitFor(() => host.textContent?.includes("r-0412") ?? false);

    const text = host.textContent ?? "";
    expect(text).toContain("Research · Oversight");
    expect(text).toContain("2 exp");
    expect(text).toContain("orx/ask-first");
    expect(text).toContain("1 live");
    // The latest experiment opens with its hypothesis, command and metric deltas.
    expect(text).toContain("uv run eval.py --policy ask-first");
    expect(text).toContain("75.1%");
    expect(text).toContain("+17.1");
    expect(text).toContain("Modal");
    expect(text).toContain("Agents that learn from feedback");
    // The live comparison ranks experiments by the primary metric.
    const figure = host.querySelector('figure[aria-label="Live comparison"]');
    expect(figure?.textContent).toContain("26 of 40 sessions");
    expect(figure?.textContent?.indexOf("ask-first")).toBeLessThan(
      figure?.textContent?.indexOf("baseline") ?? -1,
    );
    const tree = host.querySelector('ul[aria-label="Experiments"]')!;
    expect(tree.querySelectorAll("li")[1]!.className).toContain("pl-4");

    const textarea = host.querySelector<HTMLTextAreaElement>(
      'textarea[aria-label="Message the team"]',
    )!;
    await act(async () => setValue(textarea, "Wait for all 40 sessions"));
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('button[aria-label="Send"]')!
        .click(),
    );
    await waitFor(() => calls.some((call) => call.url.endsWith("/messages")));
    const sent = calls.find((call) => call.url.endsWith("/messages"))!;
    expect(sent.url).toBe(
      "/api/spaces/research/experiments/ask-first/messages",
    );
    expect(JSON.parse(sent.body ?? "{}").message).toBe(
      "Wait for all 40 sessions",
    );

    // New child opens a form that branches from the selected experiment.
    const newChild = Array.from(host.querySelectorAll("button")).find(
      (button) => button.textContent === "New child",
    )!;
    await act(async () => newChild.click());
    expect(host.textContent).toContain("Branches from orx/ask-first.");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});

test("ResearchSpacePage installs the built-in Research Space when it is missing", async () => {
  const originalFetch = globalThis.fetch;
  let installed = false;
  const bodies: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if (url === "/api/spaces/install") {
      installed = true;
      bodies.push(String(init?.body));
      return Response.json({ id: "research", installed: true, enabled: true });
    }
    if (url === "/api/spaces") {
      return Response.json(
        installed
          ? [{ id: "research", installed: true, enabled: true, screens: [] }]
          : [],
      );
    }
    if (url === "/api/spaces/research/projects") {
      return Response.json({ items: [] });
    }
    return Response.json({ items: [] });
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/spaces/research"]}>
            <ResearchSpacePage />
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await waitFor(() => host.textContent?.includes("not installed") ?? false);
    const install = Array.from(host.querySelectorAll("button")).find(
      (button) => button.textContent === "Install Research",
    )!;
    await act(async () => install.click());
    await waitFor(
      () => host.textContent?.includes("Add a research project") ?? false,
    );
    expect(JSON.parse(bodies[0] ?? "{}")).toEqual({
      source: "builtin:research",
    });
    expect(host.textContent).toContain("Add a research project");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
