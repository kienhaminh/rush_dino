import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter } = await import("react-router-dom");
const { ModelPicker } = await import("./ModelPicker");
const { settingsKeys } = await import("../../settings/api");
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
  throw new Error("Timed out waiting for the model picker");
}

const profiles = [
  {
    id: "claude",
    name: "Claude account",
    provider_kind: "anthropic",
    auth_method: "oauth",
  },
  {
    id: "router",
    name: "Router",
    provider_kind: "openrouter",
    auth_method: "apikey",
  },
  {
    id: "broken",
    name: "Broken",
    provider_kind: "openai",
    auth_method: "apikey",
  },
];
const modelsOf: Record<string, { id: string; name?: string }[]> = {
  claude: [{ id: "opus-model" }],
  router: [{ id: "router-model" }],
};

test("model picker browses connections in one popover and emits the pick", async () => {
  const fetched: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    fetched.push(path);
    const id = /\/api\/providers\/([^/]+)\/models/.exec(path)?.[1] ?? "";
    if (id === "broken")
      return new Response(JSON.stringify({ error: "Provider refused" }), {
        status: 502,
      });
    return new Response(JSON.stringify(modelsOf[id] ?? []), { status: 200 });
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  client.setQueryData(settingsKeys.profiles, profiles);
  const picks: unknown[] = [];
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const popup = () =>
    document.querySelector<HTMLElement>('[data-slot="popover-content"]');
  const item = (value: string) =>
    document.querySelector<HTMLElement>(`[cmdk-item][data-value="${value}"]`);
  const tab = (name: string) =>
    [...document.querySelectorAll<HTMLElement>('[role="tab"]')].find(
      (el) => el.getAttribute("aria-label") === name,
    );
  const open = async () => {
    await act(async () =>
      host
        .querySelector<HTMLButtonElement>('[aria-label="Choose model"]')!
        .click(),
    );
    await waitFor(() => !!popup());
  };
  try {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <QueryClientProvider client={client}>
            <ModelPicker
              profiles={profiles}
              choice={{ profileId: "claude", model: "opus-model" }}
              onChange={(next) => picks.push(next)}
              disabled={false}
            />
          </QueryClientProvider>
        </MemoryRouter>,
      ),
    );
    expect(fetched).toEqual([]);

    await open();
    // Opening lands in the search, so Enter or Space cannot save Auto.
    expect(document.activeElement?.getAttribute("aria-label")).toBe(
      "Search models",
    );
    // No menu inside the popover: connections are tabs in the popup itself.
    expect(popup()!.querySelector('[data-slot="select-trigger"]')).toBeNull();
    expect(tab("Claude account")?.getAttribute("aria-selected")).toBe("true");
    expect(tab("Router")?.getAttribute("aria-selected")).toBe("false");
    await waitFor(() => !!item("opus-model"));
    expect(item("opus-model")!.getAttribute("data-checked")).toBe("true");
    // Connections show only their logo; models read as names, not IDs.
    expect(tab("Claude account")!.textContent).toBe("");
    expect(item("opus-model")!.textContent).toBe("Opus Model");
    expect(item("router-model")).toBeNull();

    await act(async () => tab("Router")!.click());
    await waitFor(() => !!item("router-model"));
    expect(item("opus-model")).toBeNull();
    expect(fetched).toEqual([
      "/api/providers/claude/models",
      "/api/providers/router/models",
    ]);

    // A failed list shows the error and Retry, not an empty search result.
    await act(async () => tab("Broken")!.click());
    const retry = () =>
      [...popup()!.querySelectorAll("button")].find(
        (el) => el.textContent === "Retry models",
      );
    await waitFor(() => !!retry());
    expect(popup()!.querySelector("[cmdk-empty]")).toBeNull();
    await act(async () => tab("Router")!.click());
    await waitFor(() => !!item("router-model"));

    await act(async () => item("router-model")!.click());
    expect(picks).toEqual([{ profileId: "router", model: "router-model" }]);
    await waitFor(() => !popup());

    await open();
    const auto = [
      ...popup()!.querySelectorAll<HTMLButtonElement>("button"),
    ].find((el) => el.getAttribute("aria-label") === "Auto");
    expect(auto).toBeDefined();
    await act(async () => auto!.click());
    expect(picks).toEqual([
      { profileId: "router", model: "router-model" },
      null,
    ]);
  } finally {
    await act(async () => root.unmount());
    client.clear();
    host.remove();
  }
});
