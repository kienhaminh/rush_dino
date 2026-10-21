import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";
GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { ProviderSignIn } = await import("./ProviderSignIn");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
const originalFetch = globalThis.fetch;
const originalOpen = window.open;
let root: ReturnType<typeof createRoot>;
let client: InstanceType<typeof QueryClient>;
afterEach(async () => {
  await act(async () => root?.unmount());
  client?.clear();
  document.body.innerHTML = "";
  globalThis.fetch = originalFetch;
  window.open = originalOpen;
});
afterAll(() => GlobalRegistrator.unregister());
async function render() {
  client = new QueryClient();
  root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <ProviderSignIn
          profile={{
            id: "test",
            name: "ChatGPT",
            provider_kind: "openai",
            auth_method: "oauth",
            default_model: "test",
          }}
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  );
  return [...document.querySelectorAll("button")].find(
    (b) => b.textContent === "Sign in",
  );
}
async function flush() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}
test("one click opens a tab before OAuth resolves, then navigates to the validated provider", async () => {
  let respond!: (value: Response) => void;
  globalThis.fetch = (() =>
    new Promise<Response>((resolve) => {
      respond = resolve;
    })) as typeof fetch;
  const navigations: string[] = [];
  const popup = {
    opener: window,
    location: { replace: (url: string) => navigations.push(url) },
    close() {},
  };
  let opened = false;
  window.open = (() => {
    opened = true;
    return popup;
  }) as unknown as typeof window.open;
  const button = await render();
  expect(button).toBeDefined();
  await act(async () => {
    button!.click();
    expect(opened).toBe(true);
  });
  expect(navigations).toEqual([]);
  expect(popup.opener).toBeNull();
  respond(
    Response.json({
      session_id: "s",
      auth_url: "https://auth.openai.com/oauth/authorize?state=test",
      callback_listening: false,
    }),
  );
  await flush();
  expect(navigations).toEqual([
    "https://auth.openai.com/oauth/authorize?state=test",
  ]);
  expect(document.body.textContent).not.toContain("Open sign-in page");
  expect(document.querySelector("input")).not.toBeNull();
});
for (const failure of ["blocked", "server", "invalid-url"] as const) {
  test(`sign-in recovers from ${failure} without leaving an unused tab`, async () => {
    let requests = 0;
    let closed = false;
    globalThis.fetch = (async () => {
      requests++;
      return failure === "server"
        ? Response.json({ error: "Sign-in unavailable" }, { status: 500 })
        : Response.json({
            session_id: "s",
            auth_url: "https://example.com/oauth/authorize",
            callback_listening: false,
          });
    }) as typeof fetch;
    window.open = (() =>
      failure === "blocked"
        ? null
        : {
            opener: window,
            close: () => {
              closed = true;
            },
          }) as unknown as typeof window.open;
    const button = await render();
    expect(button).toBeDefined();
    await act(async () => button!.click());
    await flush();
    expect(requests).toBe(failure === "blocked" ? 0 : 1);
    expect(closed).toBe(failure !== "blocked");
    expect(document.body.textContent).toContain(
      failure === "blocked"
        ? "Allow pop-ups"
        : failure === "server"
          ? "Sign-in unavailable"
          : "unsupported sign-in URL",
    );
    expect(
      [...document.querySelectorAll("button")].some(
        (b) => b.textContent === "Sign in" && !b.disabled,
      ),
    ).toBe(true);
  });
}
