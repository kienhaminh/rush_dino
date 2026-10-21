import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { HeaderIconButton } = await import("./HeaderIconButton");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(node: React.ReactNode) {
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(host).render(node));
  return host.querySelector("button")!;
}

test("every header control is the same named icon button", async () => {
  let clicks = 0;
  const button = await render(
    <HeaderIconButton
      label="Background work"
      icon="list"
      onClick={() => clicks++}
    />,
  );
  expect(button.getAttribute("aria-label")).toBe("Background work");
  expect(button.dataset.headerControl).toBe("");
  expect(button.querySelector("svg")).not.toBeNull();
  await act(async () => button.click());
  expect(clicks).toBe(1);
});

test("a toggle reports whether its panel is open", async () => {
  const button = await render(
    <HeaderIconButton
      label="Hide runtime status"
      icon="panelR"
      aria-controls="chat-runtime-status"
      aria-expanded
    />,
  );
  expect(button.getAttribute("aria-expanded")).toBe("true");
  expect(button.getAttribute("aria-controls")).toBe("chat-runtime-status");
});
