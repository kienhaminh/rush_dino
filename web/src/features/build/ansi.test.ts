import { expect, test } from "bun:test";
import { parseAnsiLines, type AnsiSegment } from "./ansi";

const ESC = "\u001b";

/** One line's segments as `[text, style]` pairs, with only the style keys that are set. */
function shape(line: AnsiSegment[]) {
  return line.map((segment) => {
    const { text, ...style } = segment;
    return [text, style];
  });
}

test("plain text is one unstyled segment per line", () => {
  expect(parseAnsiLines(["hello", ""]).map(shape)).toEqual([
    [["hello", {}]],
    [],
  ]);
});

test("basic colours map to theme tokens and reset with 39 and 0", () => {
  const [line] = parseAnsiLines([
    `${ESC}[31mred${ESC}[39m plain ${ESC}[92mgreen${ESC}[0m end`,
  ]);
  expect(shape(line)).toEqual([
    ["red", { fg: "var(--destructive)" }],
    [" plain ", {}],
    ["green", { fg: "var(--success)" }],
    [" end", {}],
  ]);
});

test("style carries from one line to the next until reset", () => {
  const lines = parseAnsiLines([
    `${ESC}[1;33mwarn`,
    "still warn",
    `${ESC}[mdone`,
  ]);
  expect(shape(lines[1])).toEqual([
    ["still warn", { fg: "var(--attention)", bold: true }],
  ]);
  expect(shape(lines[2])).toEqual([["done", {}]]);
});

test("a caller's state continues across reads and follows a reset", () => {
  const state = {};
  parseAnsiLines([`${ESC}[34mblue`], state);
  expect(shape(parseAnsiLines(["more"], state)[0])).toEqual([
    ["more", { fg: "var(--accent-foreground)" }],
  ]);
  parseAnsiLines([`${ESC}[0m`], state);
  expect(state).toEqual({});
});

test("256-colour and 24-bit colours become rgb values", () => {
  const [line] = parseAnsiLines([
    `${ESC}[38;5;196ma${ESC}[48;5;244mb${ESC}[0m${ESC}[38;2;10;20;30mc`,
  ]);
  expect(shape(line)).toEqual([
    ["a", { fg: "rgb(255, 0, 0)" }],
    ["b", { fg: "rgb(255, 0, 0)", bg: "rgb(128, 128, 128)" }],
    ["c", { fg: "rgb(10, 20, 30)" }],
  ]);
});

test("22 clears bold and dim; 23, 24 and 27 clear their own style", () => {
  const [line] = parseAnsiLines([
    `${ESC}[1;2;3;4;7mall${ESC}[22mx${ESC}[23;24;27my`,
  ]);
  expect(shape(line)).toEqual([
    [
      "all",
      { bold: true, dim: true, italic: true, underline: true, inverse: true },
    ],
    ["x", { italic: true, underline: true, inverse: true }],
    ["y", {}],
  ]);
});

test("cursor moves, clears and OSC titles are dropped, not shown", () => {
  const [line] = parseAnsiLines([
    `${ESC}]0;title${"\u0007"}${ESC}[2K${ESC}[1Gready ${ESC}]8;;https://x.test${ESC}\\link${ESC}]8;;${ESC}\\ ${ESC}[?25lok`,
  ]);
  expect(shape(line)).toEqual([["ready link ok", {}]]);
});

test("a cut-off or unknown sequence never swallows the text after it", () => {
  const [cut, odd] = parseAnsiLines([`ok ${ESC}[38;5`, `${ESC}[99mtext${ESC}`]);
  expect(shape(cut)).toEqual([["ok ", {}]]);
  expect(shape(odd)).toEqual([["text", {}]]);
});
