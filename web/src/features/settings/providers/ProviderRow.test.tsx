import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { ProviderRow } = await import("./ProviderRow");
const { settingsKeys } = await import("../api");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("successful usage establishes connection while model test results remain separate", async () => {
  const client = new QueryClient({
    defaultOptions: { queries: { enabled: false } },
  });
  const profile = {
    id: "claude",
    name: "Claude Code",
    provider_kind: "anthropic",
    auth_method: "oauth",
  };
  client.setQueryData(settingsKeys.connection(profile.id), null);
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = (usageConnected: boolean) =>
    root.render(
      <QueryClientProvider client={client}>
        <ProviderRow
          profile={profile}
          onEdit={() => {}}
          usageConnected={usageConnected}
        />
      </QueryClientProvider>,
    );
  try {
    await act(async () => render(true));
    expect(host.querySelector('[aria-label="Connected"]')).not.toBeNull();
    expect(host.textContent).not.toContain("Not checked");
    await act(async () => {
      client.setQueryData(settingsKeys.connection(profile.id), {
        connected: true,
        message: "OK",
        checkedAt: Date.now(),
      });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(host.textContent).not.toContain("Model test passed");
    await act(async () => {
      client.setQueryData(settingsKeys.connection(profile.id), {
        connected: false,
        message: "Model unavailable",
        checkedAt: Date.now(),
      });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(host.querySelector('[aria-label="Connected"]')).not.toBeNull();
    expect(host.textContent).toContain("Model test failed");
    expect(host.textContent).toContain("Model unavailable");
    await act(async () => render(false));
    expect(host.querySelector('[aria-label="Connected"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
