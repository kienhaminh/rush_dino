import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ChannelMetrics } = await import("./ChannelMetrics");
const realFetch = globalThis.fetch;
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

test("channel metrics preserve recorded connection history, delivery, conversations and models", async () => {
  globalThis.fetch = (async () =>
    new Response(
      JSON.stringify({
        range: "7d",
        bucketUnit: "day",
        generatedAt: "2026-11-04T00:00:00Z",
        connection: {
          state: "connected",
          botUsername: "saved_bot",
          lastReceivedAt: "2026-11-03T00:00:00Z",
          lastSentAt: "2026-11-03T00:00:02Z",
          disconnects: 2,
          lastError: null,
          firstConnectedAt: "2026-10-05T00:00:00Z",
          lastConnectedAt: "2026-11-04T00:00:00Z",
          history: [
            {
              state: "connected",
              botUsername: "saved_bot",
              message: null,
              createdAt: "2026-10-05T00:00:00Z",
            },
          ],
        },
        totals: {
          receivedMessages: 2,
          replies: 1,
          activeConversations: 1,
          activeParticipants: 1,
          failedRuns: 0,
          pendingReplies: 1,
          unconfirmedReplies: 2,
          llmCalls: 1,
          promptTokens: 120,
          completionTokens: 40,
          cacheReadTokens: 60,
          estimatedCostUsd: null,
          unpricedCalls: 0,
          subscriptionCalls: 1,
          avgResponseMs: 2000,
          p95ResponseMs: 3000,
          avgQueueMs: 200,
          avgProcessingMs: 1700,
          avgDeliveryMs: 100,
          directReplies: 1,
          proactiveReplies: 0,
          silentTurns: 0,
          cooldownSkips: 0,
          mentionsOnlySkips: 0,
          retryingReplies: 0,
          cancelledReplies: 0,
          runningRuns: 0,
          awaitingApproval: 0,
          awaitingInput: 1,
        },
        timeline: [],
        conversations: [
          {
            id: "old-chat",
            title: "Earlier Telegram chat",
            kind: "private",
            lastReceivedAt: null,
            lastSentAt: null,
            lastError: null,
            totals: {
              receivedMessages: 2,
              replies: 1,
              llmCalls: 1,
              estimatedCostUsd: null,
            },
          },
        ],
        models: [
          {
            provider: "openai",
            model: "recorded-model",
            calls: 1,
            promptTokens: 120,
            completionTokens: 40,
            cacheReadTokens: 60,
            estimatedCostUsd: null,
            unpricedCalls: 0,
            subscriptionCalls: 1,
          },
        ],
      }),
    )) as typeof fetch;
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
            <ChannelMetrics />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    for (
      let i = 0;
      i < 50 && !host.textContent?.includes("Messages received");
      i++
    )
      await act(() => new Promise((r) => setTimeout(r, 5)));
    expect(host.textContent).toContain("First connected");
    expect(host.textContent).toContain("@saved_bot");
    expect(host.textContent).toContain("Connection history");
    expect(host.textContent).toContain("Earlier Telegram chat");
    expect(host.textContent).toContain("recorded-model");
    expect(host.textContent).toContain("Cached input tokens");
    expect(host.textContent).toContain("Waiting for input");
    const unconfirmed = Array.from(host.querySelectorAll("dt")).find(
      (label) => label.textContent === "Unconfirmed delivery",
    );
    expect(unconfirmed?.nextElementSibling?.textContent).toBe("2");
    expect(host.textContent).toContain("Automatic resend is stopped");
    expect(host.textContent).toContain("Subscription calls");
    expect(host.textContent).toContain("Unavailable");
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
