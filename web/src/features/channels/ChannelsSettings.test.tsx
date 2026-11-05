import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ChannelsSettings } = await import("./ChannelsSettings");
const realFetch = globalThis.fetch;
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

test("MTProto settings save credentials before selecting transport and keep a saved hash private", async () => {
  const writes: { path: string; body: unknown }[] = [];
  let transport = "bot_api";
  let rejectConfig = true;
  let connectionHealthy = false;
  let tests = 0;
  let credentials: Record<string, unknown> = {
    telegram_bot_token: "***",
    telegram_api_id: null,
    telegram_api_hash: null,
  };
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const path = String(input);
    if (path === "/api/telegram/mtproto/test" && init?.method === "POST") {
      tests++;
      return Response.json({
        connected: connectionHealthy,
        error: connectionHealthy ? null : "MTProto connection failed",
      });
    }
    if (init?.method === "PATCH") {
      const body = JSON.parse(String(init.body));
      writes.push({ path, body });
      if (path === "/api/credentials")
        credentials = { ...credentials, ...body, telegram_api_hash: "***" };
      else if (rejectConfig)
        return new Response(
          JSON.stringify({ error: "Could not activate transport" }),
          { status: 400, headers: { "content-type": "application/json" } },
        );
      else transport = body.telegram.delivery_transport;
    }
    if (path.startsWith("/api/channels/telegram/metrics"))
      return new Response("{}", { status: 503 });
    const body =
      path === "/api/credentials"
        ? credentials
        : path === "/api/config"
          ? { telegram: { delivery_transport: transport } }
          : path === "/api/telegram/status"
            ? {
                enabled: false,
                state: "disabled",
                bot_username: null,
                last_error: null,
              }
            : path === "/api/telegram/pairing"
              ? { state: "idle", paired_users: [] }
              : {
                  totals: {},
                  timeline: [],
                  conversations: [],
                  models: [],
                  connection: { history: [] },
                };
    return new Response(JSON.stringify(body), {
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const flush = async () => act(() => new Promise((r) => setTimeout(r, 15)));
  const change = async (input: HTMLInputElement, value: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
      input.dispatchEvent(new Event("change", { bubbles: true }));
    });
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ChannelsSettings />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (let i = 0; i < 50 && !host.querySelector('[value="mtproto"]'); i++)
      await flush();
    const option = host.querySelector<HTMLElement>('[value="mtproto"]')!;
    await act(async () => option.click());
    const id = host.querySelector<HTMLInputElement>("#telegram-api-id")!;
    const hash = host.querySelector<HTMLInputElement>("#telegram-api-hash")!;
    const save = [...host.querySelectorAll("button")].find(
      (button) => button.textContent === "Save transport",
    )!;
    await change(id, "0");
    await change(hash, "invalid");
    expect(save.disabled).toBe(true);
    await change(id, "12345");
    await change(hash, "0123456789abcdef0123456789abcdef");
    await act(async () => save.click());
    for (let i = 0; i < 50 && writes.length < 2; i++) await flush();
    expect(writes).toEqual([
      {
        path: "/api/credentials",
        body: {
          telegram_api_id: 12345,
          telegram_api_hash: "0123456789abcdef0123456789abcdef",
        },
      },
      {
        path: "/api/config",
        body: { telegram: { delivery_transport: "mtproto" } },
      },
    ]);
    await flush();
    expect(host.textContent).toContain("Could not activate transport");
    expect(hash.value).toBe("0123456789abcdef0123456789abcdef");
    rejectConfig = false;
    await act(async () => save.click());
    for (let i = 0; i < 50 && writes.length < 4; i++) await flush();
    await flush();
    expect(writes.slice(2)).toEqual(writes.slice(0, 2));
    expect(hash.value).toBe("");
    expect(hash.placeholder).toContain("saved");
    const testConnection = [...host.querySelectorAll("button")].find(
      (button) => button.textContent === "Test MTProto connection",
    )!;
    await act(async () => testConnection.click());
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("MTProto connection failed");
      i++
    )
      await flush();
    expect(host.textContent).toContain("MTProto connection failed");
    connectionHealthy = true;
    await act(async () => testConnection.click());
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("MTProto connection verified.");
      i++
    )
      await flush();
    expect(host.textContent).toContain("MTProto connection verified.");
    expect(tests).toBe(2);
    expect(host.textContent).not.toContain("0123456789abcdef0123456789abcdef");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    globalThis.fetch = realFetch;
  }
});
