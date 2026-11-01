import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { InlineUi, InlineUiMessage } = await import("./InlineUi");
const { InlineUiSend } = await import("./send");
type UiBlock = import("./types").UiBlock;
type UiExpr = import("./types").UiExpr;

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const lit = (value: string | number): UiExpr => ({ op: "lit", value });
const name = (value: string): UiExpr => ({ op: "name", name: value });
const times = (left: UiExpr, right: UiExpr): UiExpr => ({
  op: "binary",
  operator: "*",
  left,
  right,
});

// What the server compiles from a reply that splits its components around prose.
const controls: UiBlock = {
  version: 1,
  fallbackText: "Seats: 8",
  nodes: [
    {
      kind: "element",
      component: "State",
      props: { name: lit("seats"), value: lit(8) },
    },
    {
      kind: "element",
      component: "Slider",
      props: {
        bind: lit("seats"),
        label: lit("Seats"),
        min: lit(1),
        max: lit(50),
      },
    },
  ],
};
const summary: UiBlock = {
  version: 1,
  fallbackText: "Monthly: 232",
  nodes: [
    {
      kind: "element",
      component: "Let",
      props: { name: lit("total"), value: times(name("seats"), lit(29)) },
    },
    {
      kind: "element",
      component: "Metric",
      props: { label: lit("Monthly"), value: name("total") },
    },
    {
      kind: "element",
      component: "SendButton",
      props: {
        label: lit("Buy"),
        message: {
          op: "binary",
          operator: "+",
          left: lit("Buy "),
          right: name("seats"),
        },
      },
    },
  ],
};

test("shares state across a message's blocks and sends the reader's choice", async () => {
  const sent: string[] = [];
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  await act(async () =>
    root.render(
      <InlineUiSend.Provider value={(message) => sent.push(message)}>
        <InlineUiMessage blocks={[controls, summary]}>
          <InlineUi block={controls} />
          <p>Prose between the blocks.</p>
          <InlineUi block={summary} />
        </InlineUiMessage>
      </InlineUiSend.Provider>,
    ),
  );
  expect(container.textContent).toContain("Monthly232");

  const slider =
    container.querySelector<HTMLInputElement>("input[type=range]")!;
  await act(async () => {
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      "value",
    )!.set!;
    setValue.call(slider, "10");
    slider.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(container.textContent).toContain("Monthly290");

  await act(async () => container.querySelector("button")!.click());
  expect(sent).toEqual(["Buy 10"]);
  await act(async () => root.unmount());
});

test("disables sending while the chat cannot take a message", async () => {
  const container = document.createElement("div");
  const root = createRoot(container);
  await act(async () =>
    root.render(
      <InlineUiMessage blocks={[controls, summary]}>
        <InlineUi block={summary} />
      </InlineUiMessage>,
    ),
  );
  expect(container.querySelector("button")!.disabled).toBe(true);
  await act(async () => root.unmount());
});
