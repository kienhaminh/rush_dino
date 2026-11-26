import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { NumberInput } = await import("./number-input");
const { parseFormattedNumber } = await import("@/lib/numberFormat");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("NumberInput renders text input without spinners, formats currency/grouping, and parses raw values", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const events: { value: string; floatValue: number | undefined }[] = [];

  try {
    await act(async () => {
      root.render(
        <NumberInput
          aria-label="Weekly cap"
          prefix="$"
          thousandSeparator=","
          decimalScale={2}
          allowNegative={false}
          defaultValue={1234.5}
          onValueChange={(values) =>
            events.push({ value: values.value, floatValue: values.floatValue })
          }
        />,
      );
    });

    const input = host.querySelector<HTMLInputElement>(
      'input[aria-label="Weekly cap"]',
    )!;
    expect(input).not.toBeNull();
    expect(input.type).toBe("text");
    expect(input.inputMode).toBe("decimal");
    expect(input.value).toBe("$1,234.5");

    await act(async () => {
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )!.set!.call(input, "2500.75");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    expect(input.value).toBe("$2,500.75");
    expect(events.at(-1)).toEqual({ value: "2500.75", floatValue: 2500.75 });
    expect(parseFormattedNumber(input.value)).toBe(2500.75);
    expect(parseFormattedNumber("")).toBeNull();
    expect(parseFormattedNumber("$1,000")).toBe(1000);
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});
