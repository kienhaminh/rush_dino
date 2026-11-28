import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ChatPage } = await import("../ChatPage");
const { BotModelSettings } = await import("../bots/BotModelSettings");
const { settingsKeys } = await import("../../settings/api");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 100; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error("Timed out waiting for chat state");
}

test("chat sends without an inline model picker and leaves model routing to the server", async () => {
  sessionStorage.setItem(
    "rushdino-web-draft-v2",
    JSON.stringify({ version: 2, text: "Hello", selectedSkills: [] }),
  );
  const sent: Record<string, unknown>[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    let body: unknown = { items: [] };
    if (path.startsWith("/api/conversations/desktop/updates"))
      body = {
        kind: "snapshot",
        cursor: "initial",
        olderCursor: null,
        messages: [],
        state: { activeRun: null, pendingInputRequests: [] },
      };
    else if (path === "/api/profiles")
      body = [
        {
          id: "profile",
          name: "Profile",
          provider_kind: "openai",
          auth_method: "oauth",
        },
      ];
    else if (path === "/api/agents/main")
      body = {
        id: "main",
        name: "Dino",
        emoji: "🦕",
        workspace: "/tmp/agents/main",
        description: "Primary workspace bot",
        systemPrompt: "Be concise.",
        inboxEnabled: true,
        dataCapable: false,
        resolvedModel: "gpt-6.2-sol",
        mood: "idle",
        pendingInboxCount: 0,
        status: "healthy",
        consecutiveFailures: 0,
      };
    else if (path === "/api/config") body = { agent: {} };
    else if (path === "/api/runs" && init?.method === "POST") {
      sent.push(JSON.parse(String(init.body)));
      body = { id: "run", state: "running" };
    } else if (path === "/api/mcp/status") body = [];
    return new Response(JSON.stringify(body), { status: 200 });
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ChatPage />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    const send = () =>
      host.querySelector<HTMLButtonElement>('[aria-label="Send message"]');
    await waitFor(() => !!send() && !send()!.disabled);
    expect(
      host.querySelector('.chat-composer [aria-label="Choose model"]'),
    ).toBeNull();
    expect(
      host.querySelector('#chat-runtime-status [aria-label="Choose model"]'),
    ).not.toBeNull();
    expect(
      host.querySelector(
        '#chat-runtime-status [aria-label="Reasoning effort for Dino"]',
      ),
    ).not.toBeNull();

    await act(async () => send()!.click());
    await waitFor(() => sent.length === 1);
    expect(sent[0].message).toBe("Hello");
    expect(sent[0]).not.toHaveProperty("profileId");
    expect(sent[0]).not.toHaveProperty("model");
    expect(sent[0]).not.toHaveProperty("thinkingMode");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    sessionStorage.clear();
  }
});

test("BotModelSettings persists model, profileId, effort and oversight updates via /api/agents", async () => {
  const saves: Record<string, unknown>[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (path === "/api/agents" && init?.method === "POST") {
      const parsed = JSON.parse(String(init.body));
      saves.push(parsed);
      return new Response(
        JSON.stringify({
          id: parsed.name,
          name: "Tech Researcher",
          emoji: "🤖",
          workspace: "/tmp/agents/tech-researcher",
          description: "Researches topics",
          systemPrompt: "Be concise.",
          inboxEnabled: true,
          dataCapable: true,
          profileId: parsed.profileId ?? "connection-b",
          model: parsed.model ?? "chosen-model-b",
          effort: parsed.effort ?? "high",
          mood: "idle",
          pendingInboxCount: 0,
          status: "healthy",
          consecutiveFailures: 0,
        }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify([]), { status: 200 });
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { enabled: false, staleTime: Infinity } },
  });
  const profiles = [
    {
      id: "connection-b",
      name: "Connection B",
      provider_kind: "openai",
      auth_method: "apikey",
      base_url: "https://example.test/v1",
    },
  ];
  client.setQueryData(settingsKeys.profiles, profiles);
  client.setQueryData(settingsKeys.models("connection-b"), [
    {
      id: "chosen-model-b",
      reasoning_efforts: ["low", "medium", "high"],
    },
  ]);

  const bot = {
    id: "tech-researcher",
    name: "Tech Researcher",
    emoji: "🤖",
    workspace: "/tmp/agents/tech-researcher",
    description: "Researches topics",
    inboxEnabled: true,
    dataCapable: true,
    model: null,
    resolvedModel: "chosen-model-b",
    effort: null,
  };

  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <BotModelSettings bot={bot} />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    const chooseBtn = host.querySelector<HTMLButtonElement>(
      '[aria-label="Choose model"]',
    )!;
    expect(chooseBtn).not.toBeNull();
    await act(async () => chooseBtn.click());
    await waitFor(
      () =>
        !!document.querySelector('[cmdk-item][data-value="chosen-model-b"]'),
    );
    await act(async () =>
      document
        .querySelector<HTMLElement>('[cmdk-item][data-value="chosen-model-b"]')!
        .click(),
    );
    await waitFor(() => saves.length === 1);
    expect(saves[0]).toMatchObject({
      name: "tech-researcher",
      profileId: "connection-b",
      model: "chosen-model-b",
      create: false,
    });

    const effortTrigger = host.querySelector<HTMLButtonElement>(
      '[aria-label="Reasoning effort for Tech Researcher"]',
    )!;
    expect(effortTrigger).not.toBeNull();
    await act(async () => effortTrigger.click());
    await waitFor(
      () =>
        !!Array.from(document.querySelectorAll('[role="option"]')).find((el) =>
          el.textContent?.includes("High"),
        ),
    );
    const highOption = Array.from(
      document.querySelectorAll<HTMLElement>('[role="option"]'),
    ).find((el) => el.textContent?.includes("High"))!;
    await act(async () => highOption.click());
    await waitFor(() => saves.length === 2);
    expect(saves[1]).toMatchObject({
      name: "tech-researcher",
      effort: "high",
      create: false,
    });

    const oversightTrigger = host.querySelector<HTMLButtonElement>(
      '[aria-label="Oversight for Tech Researcher"]',
    )!;
    await act(async () => oversightTrigger.click());
    const approveOption = () => [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((el) => el.textContent === "Approve");
    await waitFor(() => Boolean(approveOption()));
    await act(async () => approveOption()!.click());
    await waitFor(() => saves.length === 3);
    expect(saves[2]).toEqual({ name: "tech-researcher", oversight: "approve", create: false });
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
