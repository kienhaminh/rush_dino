import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { ModelPicker } = await import("./ModelPicker");
type Props = React.ComponentProps<typeof ModelPicker>;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const work = {
  id: "p1",
  name: "Work",
  provider_kind: "openrouter",
  auth_method: "api_key",
  default_model: "gpt-5",
};
const home = { ...work, id: "p2", name: "Home", default_model: "sonnet" };

async function render(overrides: Partial<Props> = {}) {
  const picked: unknown[] = [];
  const props: Props = {
    profiles: [work, home],
    activeProfile: work,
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
  await act(async () => createRoot(host).render(<ModelPicker {...props} />));
  const item = (text: string) =>
    [...host.querySelectorAll<HTMLElement>('[data-slot="command-item"]')].find(
      (node) => node.textContent?.includes(text),
    );
  return { host, picked, item };
}

test("the profile default is checked until a model is picked", async () => {
  const { item } = await render();
  expect(item("Profile default")?.dataset.checked).toBe("true");
  expect(item("Profile default")?.textContent).toContain("gpt-5");
  expect(item("GPT-5")?.dataset.checked).toBe("false");
  expect(item("Qwen")?.textContent).toContain("Free");
});

test("the picked model is checked, and picking another saves it", async () => {
  const { item, picked } = await render({ model: "qwen" });
  expect(item("Qwen")?.dataset.checked).toBe("true");
  expect(item("Profile default")?.dataset.checked).toBe("false");
  await act(async () => item("GPT-5")?.click());
  expect(picked).toEqual([{ profileId: "p1", model: "gpt-5" }]);
});

test("switching profile picks that profile's default", async () => {
  const { item, picked } = await render();
  expect(item("Work")?.dataset.checked).toBe("true");
  await act(async () => item("Home")?.click());
  expect(picked).toEqual([{ profileId: "p2", model: null }]);
});

test("a single profile shows no profile list", async () => {
  const { item } = await render({ profiles: [work] });
  expect(item("Work")).toBeUndefined();
});

test("Manage providers sits at the bottom of the menu", async () => {
  const { host, item, picked } = await render();
  const items = host.querySelectorAll('[data-slot="command-item"]');
  expect(items[items.length - 1]?.textContent).toContain("Manage providers");
  await act(async () => item("Manage providers")?.click());
  expect(picked).toEqual(["manage"]);
});

test("the menu opens on the checked model", async () => {
  const { item } = await render({ model: "qwen" });
  expect(item("Qwen")?.dataset.selected).toBe("true");
});
