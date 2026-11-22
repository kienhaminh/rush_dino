import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import type { Conversation } from "./api";

GlobalRegistrator.register();
// These tests cover the diagnostic tools, which Developer mode shows.
localStorage.setItem("rushdino-web-developer-mode-v1", "on");
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { ContextWindow } = await import("./ContextWindow");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const conversation: Conversation = {
  id: "desktop",
  activeRun: null,
  pendingInputRequests: [],
  messages: [
    {
      id: "answer",
      role: "assistant",
      content: "Done",
      created_at: "2026-10-22T00:00:05Z",
      traceId: "trace",
    },
  ],
  latestMetrics: {
    provider: "openrouter",
    model: "fixture",
    promptTokens: 1800,
    completionTokens: 75,
    totalTokens: 1875,
    contextTokens: 1075,
    measuredAt: "2026-10-22T00:00:05Z",
  },
};
const root = {
  spanId: "root",
  parentSpanId: null,
  kind: "request",
  agentId: "main",
  conversationId: "desktop",
};
const parts = {
  l1Static: 100,
  l2Slow: 200,
  l3Fast: 50,
  history: 400,
  ephemeralContext: 70,
  toolResults: 60,
  unattributed: 20,
};
const call = (overrides = {}) => ({
  spanId: "last",
  parentSpanId: "root",
  kind: "llm_call",
  status: "ok",
  agentId: "main",
  conversationId: "desktop",
  provider: "openrouter",
  model: "fixture",
  promptTokens: 1000,
  completionTokens: 75,
  startedAt: "2026-10-22T00:00:04Z",
  endedAt: "2026-10-22T00:00:05Z",
  attributes: {
    purpose: "tool_loop",
    breakdownScaled: false,
    promptBreakdown: {
      ...parts,
      toolDefinitions: {
        total: 300,
        loaded: [
          { name: "bash", tokens: 180 },
          { name: "mcp_docs_search", tokens: 120 },
        ],
      },
    },
  },
  ...overrides,
});
async function render(spans: unknown[], data = conversation, compact = false) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  client.setQueryData(
    ["context-trace", "trace", data.latestMetrics?.measuredAt],
    { spans },
  );
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <QueryClientProvider client={client}>
        <ContextWindow conversation={data} enabled compact={compact} />
      </QueryClientProvider>,
    ),
  );
  return {
    host,
    client,
    text: host.textContent!,
    close: async () => {
      await act(async () => view.unmount());
      client.clear();
      host.remove();
    },
  };
}

test("last primary call shows unscaled estimates despite aggregate turn usage and later side calls", async () => {
  const view = await render([
    root,
    call({
      spanId: "first",
      startedAt: "2026-10-22T00:00:01Z",
      promptTokens: 800,
    }),
    call(),
    call({
      spanId: "side",
      startedAt: "2026-10-22T00:00:06Z",
      attributes: { purpose: "compaction" },
    }),
    call({
      spanId: "delegate",
      parentSpanId: "delegation",
      agentId: "writer",
      startedAt: "2026-10-22T00:00:07Z",
      attributes: { purpose: "chat" },
    }),
  ]);
  try {
    expect(view.text).toContain("Estimated context");
    expect(view.text).toContain("System prompt");
    expect(view.text).toContain("Tool definitions");
    expect(view.text).toContain("≈300");
    expect(view.text).not.toContain("Detailed allocation unavailable");
    expect(view.text).not.toContain("Measured usage");
  } finally {
    await view.close();
  }
});

test("provider-reported latest input is matched per call, with estimated allocations", async () => {
  const view = await render(
    [
      root,
      call({
        promptTokens: 1200,
        attributes: {
          purpose: "tool_loop",
          breakdownScaled: true,
          promptBreakdown: {
            ...parts,
            toolDefinitions: {
              total: 300,
              top: [{ name: "legacy_tool", tokens: 300 }],
            },
          },
        },
      }),
    ],
    {
      ...conversation,
      latestMetrics: {
        ...conversation.latestMetrics!,
        contextTokens: 1275,
        limitTokens: 4000,
      },
    },
  );
  try {
    expect(view.text).toContain("Estimate");
    expect(
      view.host.querySelector('[role="meter"]')?.getAttribute("aria-valuenow"),
    ).toBe("1275");
  } finally {
    await view.close();
  }
});

test("missing latest-call breakdown does not borrow an older call's tools or treat turn totals as context", async () => {
  const view = await render(
    [
      root,
      call({ spanId: "earlier", startedAt: "2026-10-22T00:00:01Z" }),
      call({ attributes: { purpose: "tool_loop" }, promptTokens: null }),
    ],
    {
      ...conversation,
      latestMetrics: { ...conversation.latestMetrics!, contextTokens: null },
    },
  );
  try {
    expect(view.text).not.toContain("bash");
    expect(view.text).not.toContain("1.8K");
    expect(view.text).toContain("unavailable");
  } finally {
    await view.close();
  }
});

for (const [name, promptTokens, cacheReadTokens, expected] of [
  ["turn totals rather than last-call context", 1800, 900, "50.0%"],
  ["reported cache miss", 1800, 0, "0.0%"],
  ["fully cached input", 1800, 1800, "100.0%"],
  ["unreported caching", 1800, null, "Unavailable"],
  ["no input tokens", 0, 0, "Unavailable"],
  ["inconsistent usage", 1800, 2000, "Unavailable"],
] as const) {
  test(`prompt cache rate: ${name}`, async () => {
    const view = await render([root, call()], {
      ...conversation,
      latestMetrics: {
        ...conversation.latestMetrics!,
        promptTokens,
        cacheReadTokens,
      },
    });
    try {
      expect(
        view.host.querySelector('[aria-label="Prompt caching"]')?.textContent,
      ).toContain(expected);
    } finally {
      await view.close();
    }
  });
}

test("collapsed context shows latest-call occupancy rather than aggregate input", async () => {
  const view = await render(
    [root, call()],
    {
      ...conversation,
      latestMetrics: { ...conversation.latestMetrics!, limitTokens: 4000 },
    },
    true,
  );
  try {
    const progress = view.host.querySelector('[role="progressbar"]');
    expect(progress?.getAttribute("aria-valuenow")).toBe("26.875");
    expect(view.text).not.toContain("System prompt");
  } finally {
    await view.close();
  }
});

test("collapsed context does not invent a percentage without a window limit", async () => {
  const view = await render([root, call()], conversation, true);
  try {
    expect(view.host.querySelector('[role="progressbar"]')).toBeNull();
    expect(view.text).toContain("Unavailable");
  } finally {
    await view.close();
  }
});

test("uses the request's actual model for breakdown when historical usage recorded the default model", async () => {
  const view = await render([
    { ...root, provider: "openai", model: "selected-model" },
    call({ provider: "openai", model: "selected-model" }),
    call({
      spanId: "side",
      provider: "openai",
      model: "selected-model",
      startedAt: "2026-10-22T00:00:06Z",
      attributes: { purpose: "compaction" },
    }),
  ]);
  try {
    expect(view.text).toContain("System prompt");
    expect(view.text).toContain("Tool definitions");
    expect(view.text).toContain("Messages");
    expect(view.text).not.toContain("Used context");
  } finally {
    await view.close();
  }
});

test("context details uses the selected call snapshot and labels historical excerpts", async () => {
  const view = await render([
    root,
    call({ inputExcerpt: "Historical snippet" }),
  ]);
  view.client.setQueryData(["request-context", "trace", "last"], {
    sections: [
      {
        label: "System prompt",
        content: "Recorded system instructions",
        truncated: false,
      },
    ],
    mediaOmitted: false,
  });
  const button = [...view.host.querySelectorAll("button")].find((item) =>
    item.textContent?.includes("View context"),
  )!;
  await act(async () => button.click());
  expect(document.body.textContent).toContain("Recorded system instructions");
  expect(document.body.textContent).toContain("Latest recorded request");
  await act(async () => {
    view.client.setQueryData(["request-context", "trace", "last"], null);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
  expect(document.body.textContent).toContain("Detailed context was not saved");
  expect(document.body.textContent).toContain("Historical snippet");
  await view.close();
});

test("manual compaction stays disabled during an active run", async () => {
  const view = await render([], {
    ...conversation,
    activeRun: {
      id: "run",
      state: "running",
      title: "Working",
      error: null,
      model: "fixture",
    },
  });
  const button = [...view.host.querySelectorAll("button")].find((item) =>
    item.textContent?.includes("Compact session"),
  )!;
  expect(button.disabled).toBe(true);
  await view.close();
});

test("manual compaction shows pending and completion without replacing recorded usage", async () => {
  const originalFetch = globalThis.fetch;
  let finish!: (response: Response) => void;
  const calls: { path: string; method?: string }[] = [];
  globalThis.fetch = ((path: string, options?: RequestInit) => {
    calls.push({ path, method: options?.method });
    return new Promise<Response>((resolve) => {
      finish = resolve;
    });
  }) as typeof fetch;
  const view = await render([root, call()], {
    ...conversation,
    latestMetrics: { ...conversation.latestMetrics!, limitTokens: 1200 },
  });
  try {
    const button = [...view.host.querySelectorAll("button")].find((item) =>
      item.textContent?.includes("Compact session"),
    )!;
    await act(async () => {
      button.click();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(button.disabled).toBe(true);
    expect(view.host.textContent).toContain("Compacting…");
    expect(calls).toEqual([
      { path: "/api/conversations/desktop/compact", method: "POST" },
    ]);
    await act(async () => {
      finish(Response.json({ status: "compacted" }));
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(button.textContent).toContain("Compacted");
    expect(button.disabled).toBe(true);
    expect(view.host.textContent).not.toContain("Context refreshed");
    expect(view.host.textContent).toContain("System prompt");
  } finally {
    globalThis.fetch = originalFetch;
    await view.close();
  }
});

test("manual compaction reports failures and can be retried", async () => {
  const originalFetch = globalThis.fetch;
  let attempts = 0;
  globalThis.fetch = (async () =>
    ++attempts === 1
      ? Response.json({ error: "Provider unavailable" }, { status: 503 })
      : Response.json({ status: "unchanged" })) as typeof fetch;
  const view = await render([root, call()], {
    ...conversation,
    latestMetrics: { ...conversation.latestMetrics!, limitTokens: 1200 },
  });
  try {
    const button = [...view.host.querySelectorAll("button")].find((item) =>
      item.textContent?.includes("Compact session"),
    )!;
    await act(async () => {
      button.click();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(view.host.querySelector('[role="alert"]')?.textContent).toContain(
      "Provider unavailable",
    );
    expect(button.disabled).toBe(false);
    await act(async () => {
      button.click();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(view.host.textContent).toContain("No older history to compact");
  } finally {
    globalThis.fetch = originalFetch;
    await view.close();
  }
});

test.each([0, 750, 751])(
  "compact threshold with %i tokens used",
  async (used) => {
    const view = await render([], {
      ...conversation,
      latestMetrics: {
        ...conversation.latestMetrics!,
        contextTokens: used,
        limitTokens: 1000,
      },
    });
    const button = [...view.host.querySelectorAll("button")].find((item) =>
      item.textContent?.includes("Compact session"),
    )!;
    expect(button.disabled).toBe(used <= 750);
    await view.close();
  },
);

test("compacted sessions do not present the previous turn's occupancy as current", async () => {
  const view = await render([root, call()], {
    ...conversation,
    latestMetrics: {
      ...conversation.latestMetrics!,
      compactedAt: "2026-10-22T00:01:00Z",
      limitTokens: 2000,
    },
  });
  try {
    expect(view.text).toContain("Context refreshed");
    expect(view.host.querySelector('[role="meter"]')).toBeNull();
  } finally {
    await view.close();
  }
});

test("without Developer mode the context shows only its share and Compact session", async () => {
  localStorage.removeItem("rushdino-web-developer-mode-v1");
  const view = await render([root, call()], {
    ...conversation,
    latestMetrics: { ...conversation.latestMetrics!, limitTokens: 10_000 },
  });
  try {
    expect(view.text).toContain("10.8% used");
    expect(view.host.querySelectorAll('[role="meter"] i')).toHaveLength(1);
    expect(view.text).toContain("Compact session");
    expect(view.text).not.toContain("System prompt");
    expect(view.text).not.toContain("Free space");
    expect(view.text).not.toContain("cached");
    expect(view.text).not.toContain("View context");
  } finally {
    await view.close();
    localStorage.setItem("rushdino-web-developer-mode-v1", "on");
  }
});
