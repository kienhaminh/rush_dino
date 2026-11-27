import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Composer } = await import("./composer");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(value: string, sending = false) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const sent: string[] = [];
  await act(async () =>
    root.render(
      <Composer
        value={value}
        onValueChange={() => {}}
        onSubmit={() => sent.push(value)}
        label="Message Dino"
        sending={sending}
      />,
    ),
  );
  const textarea = host.querySelector("textarea")!;
  const press = (init: KeyboardEventInit) =>
    act(async () => {
      textarea.dispatchEvent(
        new KeyboardEvent("keydown", { bubbles: true, ...init }),
      );
    });
  const cleanup = async () => {
    await act(async () => root.unmount());
    host.remove();
  };
  return { host, sent, press, cleanup };
}

test("Enter sends a message; Shift+Enter does not", async () => {
  const { sent, press, cleanup } = await render("hello");
  try {
    await press({ key: "Enter", shiftKey: true });
    expect(sent).toEqual([]);
    await press({ key: "Enter" });
    expect(sent).toEqual(["hello"]);
  } finally {
    await cleanup();
  }
});

test("an empty or sending composer does not send", async () => {
  for (const [value, sending] of [
    ["   ", false],
    ["hello", true],
  ] as const) {
    const { host, sent, press, cleanup } = await render(value, sending);
    try {
      await press({ key: "Enter" });
      expect(sent).toEqual([]);
      expect(
        host.querySelector<HTMLButtonElement>('button[aria-label="Send"]')
          ?.disabled,
      ).toBe(true);
    } finally {
      await cleanup();
    }
  }
});
