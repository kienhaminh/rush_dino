import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ChatPage } = await import("./ChatPage");
const { ChatComposer } = await import("./ChatComposer");
const { settingsKeys } = await import("../settings/api");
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

test("chat sends without a saved model and leaves model routing to the server", async () => {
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

test("manual model is pinned to new turns, survives remount, and Auto removes the override", async () => {
  localStorage.clear();
  sessionStorage.clear();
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
  client.setQueryData(settingsKeys.models("connection-b"), [
    { id: "chosen-model-b" },
    { id: "different-model-c" },
  ]);
  const bodies: Record<string, unknown>[] = [];
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = (key: string, running = false) =>
    root.render(
      <QueryClientProvider client={client}>
        <ChatComposer
          key={key}
          chat={
            {
              profiles: { data: profiles, isPending: false },
              config: { isPending: false, isError: false },
              submit: {
                isPending: false,
                mutateAsync: async (body: Record<string, unknown>) => {
                  bodies.push(body);
                  return { id: "run" };
                },
              },
            } as never
          }
          activeRun={
            running ? ({ id: "active-run", state: "running" } as never) : null
          }
          connectionLost={false}
          reconnecting={false}
          onReconnect={() => {}}
          awaitingMessage={false}
          runError={null}
          onSend={() => {}}
        />
      </QueryClientProvider>,
    );
  const click = async (label: string) => {
    const button = document.querySelector<HTMLButtonElement>(
      `[aria-label="${label}"]`,
    );
    expect(button).not.toBeNull();
    await act(async () => button!.click());
  };
  const choose = async (value: string) => {
    await click("Choose model");
    await waitFor(
      () => !!document.querySelector(`[cmdk-item][data-value="${value}"]`),
    );
    await act(async () =>
      document
        .querySelector<HTMLElement>(`[cmdk-item][data-value="${value}"]`)!
        .click(),
    );
    await waitFor(
      () => !document.querySelector('[aria-label="Search models"]'),
    );
  };
  const send = async (label: string) => {
    await act(async () => {
      const input = host.querySelector<HTMLTextAreaElement>("textarea")!;
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!.call(input, "Asymmetric test message");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(label);
  };
  try {
    await act(async () => render("first"));
    await choose("chosen-model-b");
    await send("Send message");
    expect(bodies[0]).toMatchObject({
      profileId: "connection-b",
      model: "chosen-model-b",
    });
    await act(async () => render("remounted", true));
    expect(
      host.querySelector('[aria-label="Choose model"]')?.textContent,
    ).toContain("chosen-model-b");
    expect(
      host.querySelector<HTMLButtonElement>('[aria-label="Choose model"]')
        ?.disabled,
    ).toBe(true);
    await send("Steer Main");
    expect(bodies[1]).toHaveProperty("steering.runId", "active-run");
    expect(bodies[1]).not.toHaveProperty("model");
    expect(bodies[1]).not.toHaveProperty("profileId");
    await act(async () => render("remounted"));
    await choose("Auto");
    await send("Send message");
    expect(bodies[2]).not.toHaveProperty("model");
    expect(bodies[2]).not.toHaveProperty("profileId");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    localStorage.clear();
    sessionStorage.clear();
  }
});
