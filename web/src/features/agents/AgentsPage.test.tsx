import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterAll, afterEach, expect, mock, test } from "bun:test";
import { MemoryRouter, Route, Routes } from "react-router-dom";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { AgentMoodBadge } = await import("./AgentMoodBadge");
const { oversightLabel } = await import("./api");
const { AgentsPage } = await import("./AgentsPage");
const { AgentPage } = await import("./AgentPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const originalFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = originalFetch;
});

async function flush() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

test("mood badge renders all 6 working moods and oversight labels", async () => {
  const host = document.createElement("div");
  const root = createRoot(host);
  const moods = [
    ["idle", "Idle"],
    ["focused", "Focused"],
    ["researching", "Researching"],
    ["collaborating", "Collaborating"],
    ["waiting_approval", "Waiting approval"],
    ["blocked", "Blocked"],
  ] as const;

  await act(async () => {
    root.render(
      <div>
        {moods.map(([mood]) => (
          <AgentMoodBadge key={mood} mood={mood} />
        ))}
      </div>,
    );
  });

  for (const [mood, label] of moods) {
    const el = host.querySelector(`[data-mood="${mood}"]`);
    expect(el?.textContent).toBe(label);
  }
  expect(oversightLabel("hand_over")).toBe("Hand over");
  expect(oversightLabel("review")).toBe("Review");
  expect(oversightLabel("approve")).toBe("Approve");
  await act(async () => {
    root.unmount();
  });
});

test("AgentsPage displays moods, starter catalog install, and loops", async () => {
  let installedScout = false;
  const fetchMock = mock(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    const method = init?.method ?? "GET";
    if (url.endsWith("/api/agents") && method === "GET") {
      return new Response(
        JSON.stringify({
          items: [
            {
              id: "forge",
              name: "Forge",
              emoji: "⚒️",
              workspace: "/tmp/forge.md",
              description: "Builds code and tests.",
              mood: "researching",
              activeTask: "Reading router tests",
              pendingInboxCount: 2,
              oversight: "review",
              owns: "Scoped code and tests",
            },
            ...(installedScout
              ? [
                  {
                    id: "scout",
                    name: "Scout",
                    emoji: "🔭",
                    workspace: "/tmp/scout.md",
                    description: "Investigates sources.",
                    mood: "idle",
                    pendingInboxCount: 0,
                    oversight: "hand_over",
                    owns: "Research briefs",
                  },
                ]
              : []),
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (url.endsWith("/api/agents/catalog")) {
      return new Response(
        JSON.stringify({
          items: [
            {
              id: "scout",
              name: "Scout",
              emoji: "🔭",
              description: "Investigates web sources.",
              tools: "web_search, read",
              modelTier: "balanced",
              temperament: "curious",
              claimTags: "research",
              owns: "Primary-source briefs",
              antiJobs: "Never edit files",
              oversight: "hand_over",
              proofRequirements: "Direct URLs",
              inboxEnabled: true,
              installed: installedScout,
            },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (url.endsWith("/api/agents/catalog/scout/install") && method === "POST") {
      installedScout = true;
      return new Response(
        JSON.stringify({
          id: "scout",
          name: "Scout",
          emoji: "🔭",
          workspace: "/tmp/scout.md",
          description: "Investigates web sources.",
          mood: "idle",
          pendingInboxCount: 0,
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (url.startsWith("/api/agent-loops") && method === "GET") {
      return new Response(
        JSON.stringify({
          items: [
            {
              id: "loop-1",
              agentId: "forge",
              name: "Nightly check",
              prompt: "Run workspace diagnostics",
              intervalSecs: 300,
              enabled: true,
              lastStatus: "dispatched",
              createdAt: "2026-11-25T00:00:00Z",
              updatedAt: "2026-11-25T00:00:00Z",
            },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    return new Response("{}", {
      status: 200,
      headers: { "content-type": "application/json" },
    });
  });
  globalThis.fetch = fetchMock as unknown as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);

  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/agents"]}>
          <Routes>
            <Route path="/agents" element={<AgentsPage />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  await flush();

  expect(host.textContent).toContain("Researching");
  expect(host.textContent).toContain("2 queued");
  expect(host.textContent).toContain("Nightly check");

  const catalogBtn = [...host.querySelectorAll("button")].find((btn) =>
    btn.textContent?.includes("Starter catalog"),
  );
  expect(catalogBtn).toBeDefined();
  await act(async () => {
    catalogBtn!.click();
  });
  await flush();

  expect(host.textContent).toContain("Primary-source briefs");
  const installBtn = [...host.querySelectorAll("button")].find(
    (btn) => btn.textContent === "Install",
  );
  expect(installBtn).toBeDefined();
  await act(async () => {
    installBtn!.click();
  });
  await flush();

  expect(installedScout).toBe(true);
  expect(host.textContent).toContain("Scout");
  await act(async () => {
    root.unmount();
  });
  client.clear();
  host.remove();
});

test("AgentPage displays Bot contract fields and recurring loops", async () => {
  globalThis.fetch = mock(async (input: RequestInfo | URL) => {
    const url = typeof input === "string" ? input : input.toString();
    if (url.endsWith("/api/agents")) {
      return new Response(
        JSON.stringify({
          items: [
            {
              id: "warden",
              name: "Warden",
              emoji: "🛡️",
              workspace: "/tmp/warden.md",
              description: "Audits diffs.",
              mood: "waiting_approval",
              activeTask: "Warden wants to run a risky command",
              pendingInboxCount: 1,
              owns: "Independent security verdicts",
              antiJobs: "Never modify production files",
              oversight: "approve",
              proofRequirements: "File:line citations",
              temperament: "stern",
            },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (url.endsWith("/api/agents/warden/runtime")) {
      return new Response(
        JSON.stringify({ files: [], skills: [], toolSections: [] }),
        { status: 200, headers: { "content-type": "application/json" } },
      );
    }
    if (url.includes("/api/agent-loops")) {
      return new Response(JSON.stringify({ items: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }
    return new Response("{}", { status: 200 });
  }) as unknown as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);

  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/agents/warden"]}>
          <Routes>
            <Route path="/agents/:id" element={<AgentPage />} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  await flush();

  expect(host.textContent).toContain("Waiting approval");
  expect(host.textContent).toContain("Independent security verdicts");
  expect(host.textContent).toContain("Never modify production files");
  expect(host.textContent).toContain("File:line citations");
  expect(host.textContent).toContain("Approve");
  await act(async () => {
    root.unmount();
  });
  client.clear();
  host.remove();
});
