import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { TypeSafeCredential } = await import("./TypeSafeCredential");
const { settingsApi, settingsKeys } = await import("../api");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("a saved TypeSafe key is unverified until an explicit remote test passes", async () => {
  const client = new QueryClient({
    defaultOptions: {
      queries: { enabled: false },
      mutations: { retry: false },
    },
  });
  client.setQueryData(settingsKeys.typeSafeConnection, null);
  const original = settingsApi.testTypeSafeConnection;
  let finish!: (result: Awaited<ReturnType<typeof original>>) => void;
  let calls = 0;
  settingsApi.testTypeSafeConnection = () => {
    calls++;
    return new Promise((resolve) => {
      finish = resolve;
    });
  };
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <TypeSafeCredential
            config={
              { agent: { typesafe_key_set: true } } as Parameters<
                typeof TypeSafeCredential
              >[0]["config"]
            }
          />
        </QueryClientProvider>,
      ),
    );
    expect(host.querySelector('[aria-label="Connected"]')).toBeNull();
    expect(calls).toBe(0);
    const button = host.querySelector<HTMLButtonElement>(
      '[aria-label="Test connection for TypeSafe"]',
    );
    expect(button).not.toBeNull();
    await act(async () => {
      button!.click();
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(calls).toBe(1);
    expect(button!.disabled).toBe(true);
    await act(async () => {
      finish({ connected: true, message: "Connected", checkedAt: Date.now() });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(host.querySelector('[aria-label="Connected"]')).not.toBeNull();
    await act(async () => {
      client.setQueryData(settingsKeys.typeSafeConnection, {
        connected: false,
        message: "TypeSafe rejected the API key.",
        checkedAt: Date.now(),
      });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(host.querySelector('[aria-label="Connected"]')).toBeNull();
    expect(host.textContent).toContain("Connection failed");
    expect(host.textContent).toContain("TypeSafe rejected the API key.");
  } finally {
    settingsApi.testTypeSafeConnection = original;
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
