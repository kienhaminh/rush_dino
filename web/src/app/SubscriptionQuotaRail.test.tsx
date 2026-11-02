import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { settingsKeys } = await import("@/features/settings/api");
const { SubscriptionQuotaRail } = await import("./SubscriptionQuotaRail");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("only connected subscriptions appear and connection changes update the rail", async () => {
  const client = new QueryClient({
    defaultOptions: { queries: { enabled: false } },
  });
  client.setQueryData(settingsKeys.profiles, [
    {
      id: "codex",
      name: "OpenAI Codex",
      provider_kind: "openai",
      auth_method: "oauth",
    },
    {
      id: "claude",
      name: "Claude Code",
      provider_kind: "anthropic",
      auth_method: "oauth",
    },
    {
      id: "api",
      name: "OpenAI API",
      provider_kind: "openai",
      auth_method: "api_key",
    },
  ]);
  client.setQueryData(settingsKeys.connection("codex"), null);
  client.setQueryData(settingsKeys.connection("claude"), null);
  client.setQueryData(settingsKeys.connection("api"), { connected: true });
  client.setQueryData(settingsKeys.usage, []);
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const names = () =>
    Array.from(host.querySelectorAll("a")).map((link) =>
      link.getAttribute("aria-label"),
    );
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter>
            <SubscriptionQuotaRail />
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
    expect(names()).toEqual([]);
    await act(async () => {
      client.setQueryData(settingsKeys.usage, [
        {
          profileId: "claude",
          status: "available",
          windows: [
            { id: "5h", label: "5-hour", usedPercent: 11, resetsAt: null },
          ],
        },
      ]);
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(names()).toEqual(["Claude Code: 89% remaining"]);
    await act(async () => {
      client.setQueryData(settingsKeys.usage, [
        {
          profileId: "claude",
          status: "available",
          windows: [
            {
              id: "anthropic.seven_day",
              label: "7-day",
              usedPercent: 70,
              windowDurationMins: 10080,
              resetsAt: null,
            },
            {
              id: "anthropic.five_hour",
              label: "5-hour",
              usedPercent: 11,
              windowDurationMins: 300,
              resetsAt: null,
            },
          ],
        },
      ]);
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(
      host
        .querySelector('[aria-label="Claude Code Current session remaining"]')
        ?.getAttribute("aria-valuenow"),
    ).toBe("89");
    expect(
      host
        .querySelector('[aria-label="Claude Code Weekly remaining"]')
        ?.getAttribute("aria-valuenow"),
    ).toBe("30");
    expect(names()).toEqual([
      "Claude Code: Current session 89% remaining · Weekly 30% remaining",
    ]);
    await act(async () => {
      client.setQueryData(settingsKeys.connection("codex"), {
        connected: true,
      });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(names()).toEqual([
      "OpenAI Codex: Quota unavailable",
      "Claude Code: Current session 89% remaining · Weekly 30% remaining",
    ]);
    await act(async () => {
      client.setQueryData(settingsKeys.connection("codex"), {
        connected: false,
      });
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(names()).toEqual([
      "Claude Code: Current session 89% remaining · Weekly 30% remaining",
    ]);
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
