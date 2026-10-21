import { describe, expect, test } from "bun:test";
import { linkLabel, parseMarkdown, splitUrls } from "./markdown.ts";

describe("parseMarkdown", () => {
  test("keeps numbered steps as an ordered list", () => {
    expect(parseMarkdown("Steps:\n1. Build\n2) Test")).toEqual([
      { type: "paragraph", content: "Steps:" },
      { type: "list", ordered: true, items: ["Build", "Test"] },
    ]);
  });
  test("keeps bullets as an unordered list", () => {
    expect(parseMarkdown("- one\n* two")).toEqual([
      { type: "list", ordered: false, items: ["one", "two"] },
    ]);
  });
  test("reads a table right after a paragraph, with alignment", () => {
    expect(
      parseMarkdown(
        "Cleanup:\n| Target | Size |\n|---|---:|\n| `~/.npm` | 796 MB |\n| logs | 4 MB\nAfter.",
      ),
    ).toEqual([
      { type: "paragraph", content: "Cleanup:" },
      {
        type: "table",
        align: [null, "right"],
        header: ["Target", "Size"],
        rows: [
          ["`~/.npm`", "796 MB"],
          ["logs", "4 MB"],
        ],
      },
      { type: "paragraph", content: "After." },
    ]);
  });
  test("keeps pipes without a delimiter row as text", () => {
    expect(parseMarkdown("a | b\nc | d")).toEqual([
      { type: "paragraph", content: "a | b\nc | d" },
    ]);
  });
  test("starts a new list when the kind changes", () => {
    expect(
      parseMarkdown("- one\n1. first").map((block) => block.ordered),
    ).toEqual([false, true]);
  });
});

describe("linkLabel", () => {
  test("drops emphasis and code marks from a link label", () => {
    expect(linkLabel("**Rust Edition 2024**")).toBe("Rust Edition 2024");
    expect(linkLabel("`main.rs`")).toBe("main.rs");
  });
});

describe("splitUrls", () => {
  test("finds bare links and leaves trailing punctuation as text", () => {
    expect(splitUrls("See https://bun.sh/docs. Or (https://a.dev/x)")).toEqual([
      "See ",
      { url: "https://bun.sh/docs" },
      ". Or (",
      { url: "https://a.dev/x" },
      ")",
    ]);
  });
  test("text without links is one piece", () => {
    expect(splitUrls("no links here")).toEqual(["no links here"]);
  });
});
