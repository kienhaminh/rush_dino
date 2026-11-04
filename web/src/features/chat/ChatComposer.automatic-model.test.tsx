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
    if (path === "/api/conversations/desktop")
      body = {
        id: "desktop",
        messages: [],
        activeRun: null,
        pendingInputRequests: [],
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
