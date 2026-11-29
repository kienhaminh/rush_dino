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
      client.setQueryData(settingsKeys.usage, [
        {
          profileId: "codex",
          status: "available",
          windows: [
            {
              id: "codex.primary",
              label: "Codex 5-hour",
              usedPercent: 10,
              windowDurationMins: 300,
              resetsAt: null,
            },
            {
              id: "codex.secondary",
              label: "Codex 7-day",
              usedPercent: 25,
              windowDurationMins: 10080,
              resetsAt: null,
            },
          ],
          credits: {
            hasCredits: true,
            unlimited: false,
            balance: 420.5,
            unit: "credits",
          },
        },
        ...(client.getQueryData<unknown[]>(settingsKeys.usage) ?? []),
      ]);
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(names()).toEqual([
      "OpenAI Codex: Current session 90% remaining · Weekly 75% remaining · Credits: 420.5 credits",
      "Claude Code: Current session 89% remaining · Weekly 30% remaining",
    ]);
    await act(async () => {
      client.setQueryData(settingsKeys.usage, [
        {
          profileId: "codex",
          status: "available",
          windows: [
            {
              id: "codex.primary",
              label: "Codex 5-hour",
              usedPercent: 100,
              windowDurationMins: 300,
              resetsAt: null,
            },
            {
              id: "codex.secondary",
              label: "Codex 7-day",
              usedPercent: 100,
              windowDurationMins: 10080,
              resetsAt: null,
            },
          ],
          credits: {
            hasCredits: true,
            unlimited: false,
            balance: 420.5,
            unit: "credits",
          },
        },
        ...(
          client.getQueryData<{ profileId: string }[]>(settingsKeys.usage) ?? []
        ).filter((item) => item.profileId !== "codex"),
      ]);
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(names()).toEqual([
      "OpenAI Codex: Using credits · Credits: 420.5 credits · Weekly 0% remaining",
      "Claude Code: Current session 89% remaining · Weekly 30% remaining",
    ]);
    const creditRing = host.querySelector(
      '[data-slot="circular-progress"][data-tone="attention"]',
    );
    expect(creditRing?.getAttribute("aria-label")).toBe(
      "OpenAI Codex using credits",
    );
    expect(creditRing?.getAttribute("aria-valuenow")).toBe("100");
    await act(async () => {
      client.setQueryData(settingsKeys.usage, [
        {
          profileId: "codex",
          status: "available",
          windows: [
            {
              id: "codex.primary",
              label: "Codex 5-hour",
              usedPercent: 100,
              windowDurationMins: 300,
              resetsAt: null,
            },
            {
              id: "codex.secondary",
              label: "Codex 7-day",
              usedPercent: 100,
              windowDurationMins: 10080,
              resetsAt: null,
            },
          ],
          credits: {
            hasCredits: false,
            unlimited: false,
            balance: 0,
            unit: "credits",
          },
        },
        ...(
          client.getQueryData<{ profileId: string }[]>(settingsKeys.usage) ?? []
        ).filter((item) => item.profileId !== "codex"),
      ]);
      await new Promise((resolve) => setTimeout(resolve, 10));
    });
    expect(
      host.querySelector(
        '[data-slot="circular-progress"][data-tone="attention"]',
      ),
    ).toBeNull();
    await act(async () => {
      client.setQueryData(settingsKeys.connection("codex"), {
        connected: false,
      });
      client.setQueryData(
        settingsKeys.usage,
        (
          client.getQueryData<{ profileId: string }[]>(settingsKeys.usage) ?? []
        ).filter((item) => item.profileId !== "codex"),
      );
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
