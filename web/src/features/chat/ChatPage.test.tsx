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

for (const state of ["failed", "aborted"] as const) {
  test(`${state} run before ledger persistence leaves the message retryable`, async () => {
    sessionStorage.clear();
    sessionStorage.setItem(
      "rushdino-web-draft-v2",
      JSON.stringify({ version: 2, text: "Try this", selectedSkills: [] }),
    );
    const sent: unknown[] = [];
    const oldRun = {
      id: "old",
      state: "failed",
      error: "Old failure",
      title: "old",
      model: "model",
    };
    const submitted = {
      id: "new",
      state: "running",
      error: null,
      title: "new",
      model: "model",
    };
    let latest = oldRun;
    let activeRun: typeof submitted | null = null;
    let runsReads = 0;
    globalThis.fetch = (async (
      input: RequestInfo | URL,
      init?: RequestInit,
    ) => {
      const path = String(input);
      let body: unknown;
      if (path === "/api/conversations/desktop")
        body = {
          id: "desktop",
          messages: [],
          activeRun,
          pendingInputRequests: [],
        };
      else if (path.startsWith("/api/runs?")) {
        runsReads++;
        body = { items: [latest] };
      } else if (path === "/api/runs" && init?.method === "POST") {
        sent.push(JSON.parse(String(init.body)));
        body = submitted;
      } else if (path === "/api/mcp/status") body = [];
      else if (path === "/api/profiles")
        body = [{ id: "profile", name: "Profile", provider: "openai" }];
      else if (path === "/api/config")
        body = {
          chat_model_choice: { profile_id: "profile", model: "model" },
          agent: {},
        };
      else body = { items: [] };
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
      const sendButton = () =>
        host.querySelector<HTMLButtonElement>('[aria-label="Send message"]');
      await waitFor(() => !!sendButton() && !sendButton()!.disabled);
      const security = host.querySelector<HTMLButtonElement>(
        '[aria-label="Security level"]',
      );
      expect(security?.textContent).toContain("Standard");
      await act(async () => security!.click());
      await waitFor(
        () => document.body.textContent?.includes("shell sandbox") === true,
      );
      expect(document.body.textContent).toContain("approvals");
      expect(document.body.textContent).toContain("your account");
      const level = state === "failed" ? "Auto Review" : "Full Access";
      await waitFor(() =>
        [...document.querySelectorAll('[role="option"]')].some((option) =>
          option.textContent?.includes(level),
        ),
      );
      const option = [
        ...document.querySelectorAll<HTMLElement>('[role="option"]'),
      ].find((item) => item.textContent?.includes(level))!;
      await act(async () => option.click());
      await act(async () => sendButton()!.click());
      await waitFor(
        () =>
          sent.length === 1 &&
          runsReads >= 2 &&
          !!host.querySelector('[aria-label="You: Try this"]'),
      );
      await waitFor(() => !!host.textContent?.includes("Sending…"));
      expect((sent[0] as { permissionPolicy: string }).permissionPolicy).toBe(
        state === "failed" ? "auto_review" : "full_access",
      );
      expect(host.textContent).not.toContain("Not sent · Old failure");
      activeRun = submitted;
      await act(async () => {
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(
        () => !!host.querySelector('[aria-label="RushDino is working"]'),
      );
      expect(host.textContent).not.toContain("Sending…");
      expect(
        [...host.querySelectorAll("button")].some(
          (button) => button.textContent === "Retry",
        ),
      ).toBe(false);
      latest = {
        ...submitted,
        state,
        error: state === "failed" ? "New failure" : null,
      };
      activeRun = null;
      await act(async () => {
        await client.invalidateQueries({ queryKey: ["runs", "desktop"] });
        await client.invalidateQueries({
          queryKey: ["conversation", "desktop"],
        });
      });
      await waitFor(() =>
        [...host.querySelectorAll("button")].some(
          (button) => button.textContent === "Retry",
        ),
      );
      expect(host.textContent).toContain(
        state === "failed"
          ? "New failure"
          : "Run ended before the message was saved",
      );
      const retry = [...host.querySelectorAll("button")].find(
        (button) => button.textContent === "Retry",
      )!;
      await act(async () => retry.click());
      await waitFor(() => sent.length === 2);
      expect(sent[1]).toEqual(sent[0]);
    } finally {
      await act(async () => root.unmount());
      client.clear();
      host.remove();
      sessionStorage.clear();
    }
  });
}
