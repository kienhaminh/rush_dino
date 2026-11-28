import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import type * as React from "react";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Composer } = await import("./composer");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(
  value: string,
  sending = false,
  extraProps: Partial<React.ComponentProps<typeof Composer>> = {},
) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const sent: string[] = [];
  const renderWith = async (
    nextValue: string,
    nextSending = sending,
    nextExtra: Partial<React.ComponentProps<typeof Composer>> = extraProps,
  ) => {
    await act(async () =>
      root.render(
        <Composer
          value={nextValue}
          onValueChange={() => {}}
          onSubmit={() => sent.push(nextValue)}
          label="Message Dino"
          sending={nextSending}
          {...nextExtra}
        />,
      ),
    );
  };
  await renderWith(value);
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
  return { host, sent, press, renderWith, cleanup };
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

test("defaults to single-row mode with a circular send button and expands cleanly for multiline", async () => {
  const { host, renderWith, cleanup } = await render("hello", false, {
    leadingTools: <button type="button">+</button>,
    trailingTools: <button type="button">mic</button>,
  });
  try {
    const group = host.querySelector('[data-variant="composer"]');
    const sendButton = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send"]',
    );
    const textareaBefore = host.querySelector("textarea");
    expect(group?.getAttribute("data-multiline")).toBe("false");
    expect(sendButton?.className).toContain("rounded-full");

    await renderWith("hello\nworld");
    const textareaAfter = host.querySelector("textarea");
    expect(group?.getAttribute("data-multiline")).toBe("true");
    expect(textareaAfter).toBe(textareaBefore);

    await renderWith("");
    expect(group?.getAttribute("data-multiline")).toBe("false");
  } finally {
    await cleanup();
  }
});

test("footer tools expand the composer while leading and trailing tools alone stay single-row", async () => {
  const { host, renderWith, cleanup } = await render("hello", false, {
    leadingTools: <button type="button">+</button>,
    trailingTools: <button type="button">mic</button>,
  });
  try {
    const group = host.querySelector('[data-variant="composer"]');
    expect(group?.getAttribute("data-multiline")).toBe("false");

    await renderWith("hello", false, {
      leadingTools: <button type="button">+</button>,
      trailingTools: <button type="button">mic</button>,
      tools: <span>Skill chip</span>,
    });
    expect(group?.getAttribute("data-multiline")).toBe("true");
  } finally {
    await cleanup();
  }
});
