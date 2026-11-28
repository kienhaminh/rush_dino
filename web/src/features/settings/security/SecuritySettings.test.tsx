import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { SecuritySettings } = await import("./SecuritySettings");
const { settingsApi, settingsKeys } = await import("../api");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 100; i++) {
    if (check()) return;
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
  }
  throw new Error("Timed out waiting for security settings");
}

async function choosePolicy(host: HTMLElement, label: string) {
  const trigger = host.querySelector<HTMLButtonElement>(
    '[aria-label="Permission policy"]',
  )!;
  await act(async () => trigger.click());
  const option = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((item) => item.textContent === label);
  expect(option).toBeDefined();
  await act(async () => option!.click());
}

test("selection saves immediately and restores the saved policy on failure", async () => {
  const client = new QueryClient({
    defaultOptions: { mutations: { retry: false } },
  });
  const config = {
    log_level: "info",
    limits: { consecutive_failures_before_pause: 3 },
    host: "localhost",
    port: 1,
    data_dir: "/tmp",
    security: { permission_policy: "standard" as const },
  };
  client.setQueryData(settingsKeys.config, config);
  const original = settingsApi.saveSecurity;
  let fail = true;
  let calls = 0;
  settingsApi.saveSecurity = async (security) => {
    calls++;
    if (fail) throw new Error("Save rejected");
    return { ...config, security };
  };
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <SecuritySettings config={config} />
        </QueryClientProvider>,
      ),
    );
    await choosePolicy(host, "Full Access");
    await waitFor(() => host.textContent?.includes("Save rejected") === true);
    expect(calls).toBe(1);
    expect(host.textContent).toContain("Save rejected");
    expect(
      host.querySelector('[aria-label="Permission policy"]')?.textContent,
    ).toContain("Standard");
    expect(
      client.getQueryData<typeof config>(settingsKeys.config)?.security
        .permission_policy,
    ).toBe("standard");
    fail = false;
    await choosePolicy(host, "Full Access");
    await waitFor(
      () =>
        client.getQueryData<typeof config>(settingsKeys.config)?.security
          .permission_policy === "full_access" &&
        !host.textContent?.includes("Saving…"),
    );
    expect(calls).toBe(2);
    expect(
      client.getQueryData<typeof config>(settingsKeys.config)?.security
        .permission_policy,
    ).toBe("full_access");
    expect(host.textContent).not.toContain("Save rejected");
  } finally {
    settingsApi.saveSecurity = original;
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("the saved value follows a settings refresh", async () => {
  const client = new QueryClient();
  const config = {
    log_level: "info",
    limits: { consecutive_failures_before_pause: 3 },
    host: "localhost",
    port: 1,
    data_dir: "/tmp",
    security: { permission_policy: "standard" as const },
  };
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = (value: "standard" | "auto_review") =>
    root.render(
      <QueryClientProvider client={client}>
        <SecuritySettings
          config={{ ...config, security: { permission_policy: value } }}
        />
      </QueryClientProvider>,
    );
  try {
    await act(async () => render("standard"));
    await act(async () => render("auto_review"));
    expect(
      host.querySelector('[aria-label="Permission policy"]')?.textContent,
    ).toContain("Auto Review");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("a pending save blocks another selection until it settles", async () => {
  const client = new QueryClient();
  const config = {
    log_level: "info",
    limits: { consecutive_failures_before_pause: 3 },
    host: "localhost",
    port: 1,
    data_dir: "/tmp",
    security: { permission_policy: "standard" as const },
  };
  const original = settingsApi.saveSecurity;
  let finish!: (
    value: Awaited<ReturnType<typeof settingsApi.saveSecurity>>,
  ) => void;
  settingsApi.saveSecurity = () =>
    new Promise((resolve) => {
      finish = resolve;
    });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <SecuritySettings config={config} />
        </QueryClientProvider>,
      ),
    );
    await choosePolicy(host, "Auto Review");
    await waitFor(() => host.textContent?.includes("Saving…") === true);
    expect(
      host.querySelector<HTMLButtonElement>('[aria-label="Permission policy"]')!
        .disabled,
    ).toBe(true);
    expect(host.textContent).toContain("Saving…");
    await act(async () => {
      finish({ ...config, security: { permission_policy: "auto_review" } });
    });
    await waitFor(
      () =>
        !host.querySelector<HTMLButtonElement>(
          '[aria-label="Permission policy"]',
        )!.disabled,
    );
    expect(
      host.querySelector<HTMLButtonElement>('[aria-label="Permission policy"]')!
        .disabled,
    ).toBe(false);
  } finally {
    settingsApi.saveSecurity = original;
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});

test("the Sandbox switch saves only itself", async () => {
  const client = new QueryClient();
  const config = {
    log_level: "info",
    limits: { consecutive_failures_before_pause: 3 },
    host: "localhost",
    port: 1,
    data_dir: "/tmp",
    security: { permission_policy: "standard" as const, sandbox: true },
  };
  client.setQueryData(settingsKeys.config, config);
  const original = settingsApi.saveSecurity;
  const saved: unknown[] = [];
  settingsApi.saveSecurity = async (security) => {
    saved.push(security);
    return { ...config, security: { ...config.security, ...security } };
  };
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <SecuritySettings config={config} />
        </QueryClientProvider>,
      ),
    );
    const toggle = host.querySelector<HTMLElement>('[aria-label="Sandbox"]')!;
    expect(toggle).not.toBeNull();
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    await act(async () => toggle.click());
    await waitFor(() => saved.length === 1);
    expect(saved[0]).toEqual({ sandbox: false });
    await waitFor(
      () =>
        client.getQueryData<typeof config>(settingsKeys.config)?.security
          .sandbox === false,
    );
  } finally {
    settingsApi.saveSecurity = original;
    await act(async () => root.unmount());
    host.remove();
    client.clear();
  }
});
