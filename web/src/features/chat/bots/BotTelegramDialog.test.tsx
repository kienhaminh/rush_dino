import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register({ url: "http://127.0.0.1:5193" });
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { ChatPage } = await import("../ChatPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 120; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 5)));
  }
  throw new Error("Timed out waiting for Telegram dialog");
}

function button(container: ParentNode, label: string) {
  return [...container.querySelectorAll("button")].find(
    (candidate) => candidate.textContent?.trim() === label,
  );
}

test("Communication holds Telegram, out of Suggested, and Connect opens the connection flow", async () => {
  let telegramState: Record<string, unknown> = {
    agentId: "main",
    connected: false,
    state: "disconnected",
    paired: false,
    tokenConfigured: false,
  };
  const requests: { method: string; path: string; body?: unknown }[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    const method = init?.method ?? "GET";
    if (path === "/api/agents/main/telegram") {
      if (method === "PUT") {
        const body = init?.body ? JSON.parse(String(init.body)) : {};
        requests.push({ method, path, body });
        telegramState = {
          agentId: "main",
          connected: true,
          state: "pairing",
          botUsername: "my_dino_bot",
          botDisplayName: "Dino Bot",
          paired: false,
          pairingCode: "K7M4P2",
          pairingExpiresAt: "2026-11-28T01:00:00Z",
          tokenConfigured: true,
        };
      } else if (method === "DELETE") {
        requests.push({ method, path });
        telegramState = {
          agentId: "main",
          connected: false,
          state: "disconnected",
          paired: false,
          tokenConfigured: false,
        };
      }
      return Response.json(telegramState);
    }
    if (path === "/api/agents/main") {
      return Response.json({ id: "main", name: "Dino", workspace: "/tmp" });
    }
    if (path === "/api/agents") return Response.json({ items: [] });
    if (path === "/api/attention") return Response.json({ items: [] });
    if (path === "/api/tasks") return Response.json({ items: [] });
    if (path === "/api/profiles") return Response.json([]);
    if (path.startsWith("/api/conversations/desktop/updates")) {
      return Response.json({
        kind: "snapshot",
        cursor: "c1",
        olderCursor: null,
        messages: [],
        state: { pendingInputRequests: [] },
      });
    }
    return Response.json({ items: [] });
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/chat"]}>
            <Routes>
              <Route path="/chat" element={<ChatPage />} />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );

    const section = (name: string) =>
      host.querySelector(`section[aria-label="${name}"]`)!;
    const telegramCard = (label: string) =>
      section("Communication").querySelector<HTMLButtonElement>(
        `button[aria-label="${label}"]`,
      );
    await waitFor(() => Boolean(telegramCard("Connect Telegram")));
    expect(button(section("Communication"), "Connect")).toBeUndefined();
    expect(section("Suggested").textContent).not.toContain("Telegram");
    expect(section("Communication").textContent).toContain(
      "Chat with Dino outside the app",
    );

    await act(async () => telegramCard("Connect Telegram")!.click());
    const dialog = () => document.querySelector('[role="dialog"]')!;
    await waitFor(() =>
      Boolean(dialog()?.textContent?.includes("Telegram · Dino")),
    );

    // Empty submit validates and focuses the token field.
    await act(async () => button(dialog(), "Connect")!.click());
    expect(dialog().textContent).toContain("Enter a Telegram bot token");
    const input = dialog().querySelector<HTMLInputElement>(
      'input[name="botToken"]',
    )!;
    expect(document.activeElement).toBe(input);

    // Valid token connects and reveals pairing instructions.
    const setter = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    await act(async () => {
      setter.call(input, "123456:TEST_TOKEN");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => button(dialog(), "Connect")!.click());
    await waitFor(() =>
      Boolean(dialog().textContent?.includes("/pair K7M4P2")),
    );
    expect(dialog().textContent).toContain("@my_dino_bot");
    expect(requests[0]).toEqual({
      method: "PUT",
      path: "/api/agents/main/telegram",
      body: { botToken: "123456:TEST_TOKEN" },
    });

    // Disconnect returns to disconnected state.
    await act(async () => button(dialog(), "Disconnect")!.click());
    await waitFor(() => Boolean(telegramCard("Connect Telegram")));
    expect(requests[1]).toEqual({
      method: "DELETE",
      path: "/api/agents/main/telegram",
    });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
