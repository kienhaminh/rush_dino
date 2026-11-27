import { expect, test } from "bun:test";
import { buildTree, docFiles, parsePatch } from "./buildFiles";

test("buildTree nests paths with folders before files", () => {
  const tree = buildTree(["src/b.ts", "README.md", "src/a/x.ts", "src/a.ts"]);
  expect(tree.map((n) => n.name)).toEqual(["src", "README.md"]);
  const src = tree[0]!;
  expect(src.children!.map((n) => n.path)).toEqual([
    "src/a",
    "src/a.ts",
    "src/b.ts",
  ]);
  expect(src.children![0]!.children!.map((n) => n.path)).toEqual([
    "src/a/x.ts",
  ]);
});

test("docFiles lists Markdown with README and top-level guides first", () => {
  expect(
    docFiles(["web/README.md", "docs/z.md", "AGENTS.md", "README.md", "a.ts"]),
  ).toEqual(["README.md", "AGENTS.md", "docs/z.md", "web/README.md"]);
});

test("parsePatch numbers both sides from each hunk", () => {
  const lines = parsePatch(
    [
      "diff --git a/a.txt b/a.txt",
      "--- a/a.txt",
      "+++ b/a.txt",
      "@@ -1,2 +1,3 @@",
      " one",
      "-two",
      "+2",
      "+three",
      "\\ No newline at end of file",
    ].join("\n"),
  );
  expect(lines).toEqual([
    { kind: "hunk", text: "@@ -1,2 +1,3 @@" },
    { kind: "context", text: "one", oldLine: 1, newLine: 1 },
    { kind: "del", text: "two", oldLine: 2, newLine: null },
    { kind: "add", text: "2", oldLine: null, newLine: 2 },
    { kind: "add", text: "three", oldLine: null, newLine: 3 },
  ]);
});
