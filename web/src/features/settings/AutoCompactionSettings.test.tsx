import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { AutoCompactionSettings } = await import("./AutoCompactionSettings");
const realFetch = globalThis.fetch;
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

test("global maintenance loads saved values, validates edits and saves only its settings with retry", async () => {
  let fail = true;
  const writes: unknown[] = [];
  const config = {
    agent: { model_selection: "auto" },
    compaction: { threshold: 0.75, keep_recent: 0.3 },
    auto_compaction: {
      enabled: false,
      idle_minutes: 30,
      context_threshold_percent: 70,
    },
  };
  globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
    if (init?.method === "PATCH") {
      writes.push(JSON.parse(String(init.body)));
      if (fail)
        return Response.json({ error: "Save rejected" }, { status: 400 });
      return Response.json({
        ...config,
        compaction: { threshold: 0.85, keep_recent: 0.4 },
        auto_compaction: {
          enabled: true,
          idle_minutes: 45,
          context_threshold_percent: 0,
        },
      });
    }
    return Response.json(config);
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
        <QueryClientProvider client={client}>
          <AutoCompactionSettings />
        </QueryClientProvider>,
      ),
    );
    for (let i = 0; i < 50 && !host.querySelector('input[type="number"]'); i++)
      await flush();
    const check = host.querySelector<HTMLButtonElement>('[role="checkbox"]')!;
    const idle = host.querySelector<HTMLInputElement>(
      'input[name="idleMinutes"]',
    )!;
    const threshold = host.querySelector<HTMLInputElement>(
      'input[name="contextThreshold"]',
    )!;
    const running = host.querySelector<HTMLInputElement>(
      'input[name="runningThreshold"]',
    )!;
    const retention = host.querySelector<HTMLInputElement>(
      'input[name="retention"]',
    )!;
    const submit = host.querySelector<HTMLButtonElement>(
      'button[type="submit"]',
    )!;
    expect(check.getAttribute("aria-checked")).toBe("false");
    expect(idle.value).toBe("30");
    expect(threshold.value).toBe("70");
    expect(running.value).toBe("75");
    expect(retention.value).toBe("30");
    expect(running.disabled).toBe(false);
    expect(retention.disabled).toBe(false);
    await act(async () => check.click());
    await change(idle, "0");
    expect(submit.disabled).toBe(true);
    await change(idle, "45");
    await change(threshold, "0");
    await change(running, "40");
    await change(retention, "40");
    expect(submit.disabled).toBe(true);
    await change(running, "99");
    await change(retention, "96");
    expect(submit.disabled).toBe(true);
    await change(running, "85");
    await change(retention, "40");
    expect(submit.disabled).toBe(false);
    expect(host.textContent).toContain("0 means no minimum");
    await act(async () => submit.click());
    await flush();
    expect(host.textContent).toContain("Save rejected");
    expect(idle.value).toBe("45");
    expect(threshold.value).toBe("0");
    expect(running.value).toBe("85");
    expect(retention.value).toBe("40");
    expect(writes[0]).toEqual({
      compaction: { threshold: 0.85, keep_recent: 0.4 },
      auto_compaction: {
        enabled: true,
        idle_minutes: 45,
        context_threshold_percent: 0,
      },
    });
    fail = false;
    await act(async () => submit.click());
    await flush();
    expect(host.textContent).toContain("Saved");
    expect(writes).toHaveLength(2);
    expect(submit.disabled).toBe(true);
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
    globalThis.fetch = realFetch;
  }
});
