import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, afterEach, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { ModelPicker } = await import("./ModelPicker");
const { Popover } = await import("@/components/ui/popover");
const mounted: { root: ReturnType<typeof createRoot>; host: HTMLElement }[] =
  [];
afterEach(async () => {
  for (const { root, host } of mounted.splice(0)) {
    await act(async () => root.unmount());
    host.remove();
  }
});
type Props = React.ComponentProps<typeof ModelPicker>;

test("reasoning selection changes effort without selecting a model", async () => {
  const efforts: string[] = [];
  const { host, picked, type } = await render({
    model: "gpt-5",
    models: [
      {
        id: "gpt-5",
        is_reasoning: true,
        reasoning_efforts: ["low", "medium", "high"],
      },
    ],
    reasoning: {
      value: "default",
      automatic: false,
      onChange: (value) => efforts.push(value),
    },
  });
  await type("no-match");
  const trigger = host.querySelector<HTMLElement>(
    '[aria-label="Reasoning effort"]',
  );
  expect(trigger).not.toBeNull();
  await act(async () => trigger!.click());
  const high = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((node) => node.textContent === "High");
  expect(high).toBeDefined();
  await act(async () => high!.click());
  expect(efforts).toEqual(["high"]);
  expect(picked).toEqual([]);
});

test("effort options come from model capabilities, not its reasoning flag", async () => {
  const { host } = await render({
    model: "pro",
    models: [
      { id: "pro", is_reasoning: true, reasoning_efforts: ["high", "max"] },
    ],
    reasoning: { value: "default", automatic: false, onChange: () => {} },
  });
  await act(async () =>
    host.querySelector<HTMLElement>('[aria-label="Reasoning effort"]')!.click(),
  );
  const labels = [...document.querySelectorAll('[role="option"]')].map(
    (n) => n.textContent,
  );
  expect(labels).toContain("Max");
  expect(labels).toContain("High");
  expect(labels).not.toContain("Low");
  expect(labels).not.toContain("Medium");
});

test("unknown effort capabilities do not guess supported levels", async () => {
  const { host } = await render({
    model: "unknown",
    models: [{ id: "unknown", is_reasoning: true }],
    reasoning: { value: "high", automatic: false, onChange: () => {} },
  });
  expect(host.querySelector('[aria-label="Reasoning effort"]')).toBeNull();
});

test("automatic routing owns effort selection", async () => {
  const { host } = await render({
    model: "gpt-5",
    models: [
      {
        id: "gpt-5",
        is_reasoning: true,
        reasoning_efforts: ["low", "medium", "high"],
      },
    ],
    reasoning: { value: "default", automatic: true, onChange: () => {} },
  });
  expect(host.textContent).toContain("Chosen automatically with the model.");
  expect(host.querySelector('[aria-label="Reasoning effort"]')).toBeNull();
});

test("unselected and non-reasoning models have no effort control", async () => {
  for (const model of [null, "plain"]) {
    const { host } = await render({
      model,
      models: [{ id: "plain", is_reasoning: false }],
      reasoning: { value: "high", automatic: false, onChange: () => {} },
    });
    expect(host.querySelector('[aria-label="Reasoning effort"]')).toBeNull();
  }
});

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const work = {
  id: "p1",
  name: "Work",
  provider_kind: "openrouter",
  auth_method: "api_key",
};
const home = { ...work, id: "p2", name: "Home" };
const local = {
  ...work,
  id: "p3",
  name: "Local",
  provider_kind: "ollama",
  auth_method: "none",
};

async function render(overrides: Partial<Props> = {}) {
  const picked: unknown[] = [];
  const props: Props = {
    profiles: [work, home],
    activeProfile: work,
    onBrowse: (profileId) => picked.push({ browse: profileId }),
    models: [
      { id: "gpt-5", name: "GPT-5" },
      { id: "qwen", name: "Qwen", is_free: true },
    ],
    model: null,
    loading: false,
    disabled: false,
    onSelect: (choice) => picked.push(choice),
    onManage: () => picked.push("manage"),
    ...overrides,
  };
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  mounted.push({ root, host });
  await act(async () =>
    root.render(
      <Popover>
        <ModelPicker {...props} />
      </Popover>,
    ),
  );
  const item = (text: string) =>
    [...host.querySelectorAll<HTMLElement>('[data-slot="command-item"]')].find(
      (node) => node.textContent?.includes(text),
    );
  const type = (text: string) =>
    act(async () => {
      const input = host.querySelector<HTMLInputElement>(
        '[data-slot="command-input"]',
      )!;
      const setValue = Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )!.set!;
      setValue.call(input, text);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  return { host, picked, item, type };
}

test("nothing is checked until a model is chosen", async () => {
  const { item } = await render();
  expect(item("Profile default")).toBeUndefined();
  expect(item("GPT-5")?.dataset.checked).toBe("false");
  expect(item("Qwen")?.dataset.checked).toBe("false");
  expect(item("Qwen")?.textContent).toContain("Free");
});

test("the chosen model is checked, and picking another saves it", async () => {
  const { item, picked } = await render({ model: "qwen" });
  expect(item("Qwen")?.dataset.checked).toBe("true");
  await act(async () => item("GPT-5")?.click());
  expect(picked).toEqual([{ profileId: "p1", model: "gpt-5" }]);
});

test("switching profile shows its models without choosing one", async () => {
  const { host, picked } = await render();
  expect(host.querySelector('[aria-label="Provider"]')?.textContent).toContain(
    "Work",
  );
  await act(async () =>
    (host.querySelector('[aria-label="Provider"]') as HTMLElement).click(),
  );
  const homeOption = [
    ...document.querySelectorAll<HTMLElement>('[role="option"]'),
  ].find((node) => node.textContent === "Home");
  expect(homeOption).toBeDefined();
  await act(async () => homeOption!.click());
  expect(picked).toEqual([{ browse: "p2" }]);
});

test("a local profile takes a typed model id", async () => {
  const { item, picked, type } = await render({
    activeProfile: local,
    models: [],
  });
  await type("qwen3:8b");
  await act(async () => item("Use “qwen3:8b”")?.click());
  expect(picked).toEqual([{ profileId: "p3", model: "qwen3:8b" }]);
});

test("a catalog profile offers no typed model id", async () => {
  const { item, type } = await render();
  await type("made-up/model");
  expect(item("Use “made-up/model”")).toBeUndefined();
});

test("a single profile shows no profile list", async () => {
  const { host } = await render({ profiles: [work] });
  expect(host.querySelector('[aria-label="Provider"]')).toBeNull();
  expect(host.textContent).toContain("Work");
});

test("provider management remains available after a model search", async () => {
  const { host, picked, type } = await render();
  await type("no-match");
  expect(host.querySelector('[aria-label="Provider"]')).not.toBeNull();
  const manage = [...host.querySelectorAll("button")].find((node) =>
    node.textContent?.includes("Manage providers"),
  );
  expect(manage).toBeDefined();
  await act(async () => manage!.click());
  expect(picked).toEqual(["manage"]);
});

test("the menu opens on the checked model", async () => {
  const { item } = await render({ model: "qwen" });
  expect(item("Qwen")?.dataset.selected).toBe("true");
});

test("loading a catalog does not report an empty search result", async () => {
  const { host } = await render({ models: [], loading: true });
  expect(host.querySelector('[role="status"]')?.textContent).toContain(
    "Loading models",
  );
  expect(host.textContent).not.toContain("No matching model");
});
